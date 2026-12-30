use crate::decoder::{is_raw_path, is_supported_photo};
use crate::metadata::{PhotoMetadata, TechnicalMeta, read_metadata, write_metadata};
use crate::rename::sanitize_filename_stem;
use crate::templates::{MetadataTemplate, VariableContext, resolve_variables};
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum IngestMode {
    #[default]
    Copy,
    Move,
}

impl IngestMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy (Safe)",
            Self::Move => "Move",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IngestConfig {
    pub source_dir: PathBuf,
    /// Additional source cards/folders for multi-source ingest (PR #147).
    pub extra_source_dirs: Vec<PathBuf>,
    pub dest_root: PathBuf,
    /// Optional secondary backup root written & checksum-verified in the same pass.
    pub backup_root: Option<PathBuf>,
    /// Additional backup roots for 3+ destination dual/triple-copy ingest (PR #147).
    pub extra_backup_roots: Vec<PathBuf>,
    /// Optional subfolder template under `dest_root`, e.g. `{date:YYYY-MM-DD}_{event}`.
    pub subfolder_pattern: String,
    /// Optional filename stem template (empty = preserve original filename).
    pub rename_pattern: String,
    pub start_sequence: usize,
    pub recursive: bool,
    pub skip_duplicates: bool,
    /// Verify copied bytes with SHA-256 before completing (and before releasing Move sources).
    pub verify_checksum: bool,
    pub mode: IngestMode,
    pub template_name: Option<String>,
    /// Expand `{variables}` in metadata automatically during ingest (PR #147).
    pub process_variables_on_import: bool,
    /// Automatically run face detection on the destination folder after a non-cancelled ingest.
    pub scan_faces_after_import: bool,
    /// Automatically queue newly ingested photos into background Auto Draft after import.
    pub auto_draft_after_import: bool,
    /// Separate RAW and JPEG/non-RAW files into `RAW/` and `JPEG/` subfolders inside each shoot folder.
    #[serde(default)]
    pub separate_raw_jpeg_subfolders: bool,
}

impl Default for IngestConfig {
    fn default() -> Self {
        let dest_root = dirs::picture_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            source_dir: PathBuf::new(),
            extra_source_dirs: Vec::new(),
            dest_root,
            backup_root: None,
            extra_backup_roots: Vec::new(),
            subfolder_pattern: "{date:YYYY-MM-DD}".to_string(),
            rename_pattern: String::new(),
            start_sequence: 1,
            recursive: true,
            skip_duplicates: true,
            verify_checksum: true,
            mode: IngestMode::Copy,
            template_name: None,
            process_variables_on_import: true,
            scan_faces_after_import: false,
            auto_draft_after_import: false,
            separate_raw_jpeg_subfolders: false,
        }
    }
}

impl IngestConfig {
    /// All active backup roots (primary `backup_root` + `extra_backup_roots`), deduplicated.
    pub fn all_backup_roots(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for p in self
            .backup_root
            .iter()
            .chain(self.extra_backup_roots.iter())
        {
            if !p.as_os_str().is_empty() && !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    /// All active source directories (primary `source_dir` + `extra_source_dirs`), deduplicated.
    pub fn all_source_dirs(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for p in std::iter::once(&self.source_dir).chain(self.extra_source_dirs.iter()) {
            if !p.as_os_str().is_empty() && p.is_dir() && !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestFileOutcome {
    Ingested(PathBuf),
    SkippedDuplicate(PathBuf),
}

#[derive(Debug, Clone, Default)]
pub struct IngestSummary {
    pub ingested: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub dest_dir: PathBuf,
    pub imported_folders: Vec<PathBuf>,
    /// Destination folders that actually received at least one newly copied/moved file.
    pub copied_folders: Vec<PathBuf>,
    pub ingested_paths: Vec<PathBuf>,
    pub errors: Vec<String>,
}

/// Discover existing subdirectories under `dest_root` matching a date prefix (e.g. `2026-12-19`)
/// so photographers can reuse an existing same-day assignment folder during ingest.
pub fn find_matching_date_folders(dest_root: &Path, date_prefix: &str) -> Vec<PathBuf> {
    let prefix = date_prefix.trim();
    if prefix.is_empty() || !dest_root.is_dir() {
        return Vec::new();
    }
    let Ok(rd) = std::fs::read_dir(dest_root) else {
        return Vec::new();
    };
    let mut matches: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|name| name.starts_with(prefix))
                    .unwrap_or(false)
        })
        .collect();
    matches.sort();
    matches
}

/// Recursively (or flatly) scan all configured source folders/cards with cross-source deduplication (PR #147/#148).
pub fn scan_all_ingest_sources(config: &IngestConfig) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for dir in config.all_source_dirs() {
        for p in scan_ingest_sources(&dir, config.recursive) {
            let key = p.canonicalize().unwrap_or_else(|_| p.clone());
            if seen.insert(key) {
                out.push(p);
            }
        }
    }
    out
}

/// Recursively (or flatly) scan a source folder / memory card (e.g. `DCIM/100CANON`) for supported photos.
pub fn scan_ingest_sources(source_dir: &Path, recursive: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_sources_inner(source_dir, recursive, 0, &mut out);
    out.sort_by(|a, b| {
        a.to_string_lossy()
            .to_lowercase()
            .cmp(&b.to_string_lossy().to_lowercase())
    });
    out
}

fn collect_sources_inner(dir: &Path, recursive: bool, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 8 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if name.is_empty() || name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if recursive {
                collect_sources_inner(&path, true, depth + 1, out);
            }
        } else if path.is_file() && is_supported_photo(&path) {
            out.push(path);
        }
    }
}

/// Resolve destination directory for a specific photo (expanding per-photo `{dateCaptured:...}`,
/// `{camera}`, `{event}`, `{folder}`, etc. so multi-day SD cards sort cleanly into per-day folders).
pub fn resolve_ingest_dest_dir_for_photo(
    config: &IngestConfig,
    photo_path: &Path,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
    seq: usize,
) -> PathBuf {
    let raw = config.subfolder_pattern.trim();
    if raw.is_empty() {
        return config.dest_root.clone();
    }
    let ctx = VariableContext {
        metadata: meta,
        technical: tech,
        photo_path,
        custom_vars,
        sequence_index: seq,
    };
    let expanded = resolve_variables(raw, &ctx);
    let mut dir = config.dest_root.clone();
    for seg in expanded.split(['/', '\\']) {
        let cleaned = sanitize_filename_stem(seg.trim());
        let cleaned = cleaned.trim_matches('_').trim();
        if !cleaned.is_empty() && cleaned != "." && cleaned != ".." {
            dir.push(cleaned);
        }
    }
    dir
}

/// Resolve the preview destination directory using a real sample photo's EXIF/metadata when available
/// (falling back to empty metadata if no sample photo has been scanned yet).
#[allow(dead_code)]
pub fn resolve_ingest_dest_dir_with_sample(
    config: &IngestConfig,
    sample_photo: Option<&Path>,
    custom_vars: &BTreeMap<String, String>,
) -> PathBuf {
    if let Some(sample) = sample_photo {
        let bundle = read_metadata(sample);
        resolve_ingest_dest_dir_for_photo(
            config,
            sample,
            &bundle.metadata,
            &bundle.technical,
            custom_vars,
            config.start_sequence.max(1),
        )
    } else {
        resolve_ingest_dest_dir(config, custom_vars)
    }
}

/// Resolve the preview destination directory (expanding `{date:...}`, `{event}`, `{folder}`, etc.).
pub fn resolve_ingest_dest_dir(
    config: &IngestConfig,
    custom_vars: &BTreeMap<String, String>,
) -> PathBuf {
    let dummy_meta = PhotoMetadata::default();
    let dummy_tech = TechnicalMeta::default();
    resolve_ingest_dest_dir_for_photo(
        config,
        &config.source_dir,
        &dummy_meta,
        &dummy_tech,
        custom_vars,
        config.start_sequence.max(1),
    )
}

/// Compute target filename (with extension) for one source photo.
pub fn resolve_ingest_filename(
    source_path: &Path,
    pattern: &str,
    sequence_index: usize,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    custom_vars: &BTreeMap<String, String>,
) -> String {
    let orig_name = source_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("photo.jpg")
        .to_string();
    let pat = pattern.trim();
    if pat.is_empty() {
        return orig_name;
    }
    let ext = source_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let ctx = VariableContext {
        metadata: meta,
        technical: tech,
        photo_path: source_path,
        custom_vars,
        sequence_index,
    };
    let expanded = resolve_variables(pat, &ctx);
    let stem = sanitize_filename_stem(&expanded);
    let stem = if stem.is_empty() {
        source_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("photo")
            .to_string()
    } else {
        stem
    };
    if ext.is_empty() {
        stem
    } else {
        format!("{stem}.{ext}")
    }
}

/// Execute ingest of a batch of photos from `config.source_dir` into the resolved destination folder.
#[allow(dead_code)]
pub fn run_ingest_batch(
    config: &IngestConfig,
    sources: &[PathBuf],
    template: Option<&MetadataTemplate>,
    custom_vars: &BTreeMap<String, String>,
) -> Result<IngestSummary> {
    let never_cancel = AtomicBool::new(false);
    run_ingest_batch_cancellable(config, sources, template, custom_vars, &never_cancel)
}

/// Execute ingest with cooperative cancellation between files.
#[allow(dead_code)]
pub fn run_ingest_batch_cancellable(
    config: &IngestConfig,
    sources: &[PathBuf],
    template: Option<&MetadataTemplate>,
    custom_vars: &BTreeMap<String, String>,
    cancel: &AtomicBool,
) -> Result<IngestSummary> {
    run_ingest_batch_with_mission(config, sources, template, None, custom_vars, cancel)
}

/// Execute ingest with optional Planned Mission metadata (already sanitized via
/// `PlannedMission::effective_metadata_for_ingest`, so `person_shown` is never stamped)
/// and cooperative cancellation between files.
pub fn run_ingest_batch_with_mission(
    config: &IngestConfig,
    sources: &[PathBuf],
    template: Option<&MetadataTemplate>,
    mission_meta: Option<&PhotoMetadata>,
    custom_vars: &BTreeMap<String, String>,
    cancel: &AtomicBool,
) -> Result<IngestSummary> {
    if config.dest_root.as_os_str().is_empty() {
        return Err(anyhow!("Destination folder is empty"));
    }
    let preview_dest_dir = resolve_ingest_dest_dir(config, custom_vars);

    let mut summary = IngestSummary {
        dest_dir: preview_dest_dir,
        ..Default::default()
    };

    // Share sequence numbers across RAW+JPEG pairs in the same folder with matching stem
    let mut stem_seq: std::collections::HashMap<(PathBuf, String), usize> =
        std::collections::HashMap::new();
    let mut next_seq = config.start_sequence.max(1);
    let mut first_real_dest: Option<PathBuf> = None;
    // SwiftUI's import ledger in the destination root (D17), shared by both apps.
    let ledger = config
        .skip_duplicates
        .then(|| crate::import_ledger::LedgerIndex::load(&config.dest_root));

    for src in sources {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        let key = (
            src.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
            src.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase(),
        );
        let seq = *stem_seq.entry(key).or_insert_with(|| {
            let s = next_seq;
            next_seq += 1;
            s
        });
        match ingest_single_file(
            src,
            config,
            seq,
            template,
            mission_meta,
            custom_vars,
            ledger.as_ref(),
        ) {
            Ok(IngestFileOutcome::Ingested(p)) => {
                if let Some(parent) = p.parent() {
                    let parent_buf = parent.to_path_buf();
                    if first_real_dest.is_none() {
                        first_real_dest = Some(parent_buf.clone());
                    }
                    if !summary.imported_folders.contains(&parent_buf) {
                        summary.imported_folders.push(parent_buf.clone());
                    }
                    if !summary.copied_folders.contains(&parent_buf) {
                        summary.copied_folders.push(parent_buf);
                    }
                }
                summary.ingested_paths.push(p);
                summary.ingested += 1;
            }
            Ok(IngestFileOutcome::SkippedDuplicate(p)) => {
                if let Some(parent) = p.parent() {
                    let parent_buf = parent.to_path_buf();
                    if first_real_dest.is_none() {
                        first_real_dest = Some(parent_buf.clone());
                    }
                    if !summary.imported_folders.contains(&parent_buf) {
                        summary.imported_folders.push(parent_buf);
                    }
                }
                summary.skipped += 1;
            }
            Err(err) => {
                summary.failed += 1;
                summary.errors.push(format!(
                    "{}: {err}",
                    src.file_name().and_then(|s| s.to_str()).unwrap_or("?")
                ));
            }
        }
    }
    if let Some(d) = first_real_dest {
        summary.dest_dir = d;
    }

    Ok(summary)
}

/// Suggest shoot split boundaries on a multi-event memory card where consecutive capture
/// timestamps cross from one scheduled mission window into another.
#[allow(dead_code)]
pub fn mission_suggested_split_boundaries(
    capture_dates: &[chrono::NaiveDateTime],
    missions: &[&crate::planning::PlannedMission],
) -> Vec<usize> {
    if capture_dates.len() < 2 || missions.len() < 2 {
        return Vec::new();
    }
    let mission_for = |dt: chrono::NaiveDateTime| -> Option<&str> {
        let day_str = dt.date().format("%Y-%m-%d").to_string();
        let mins = (dt.time().hour() * 60 + dt.time().minute()) as i32;
        missions
            .iter()
            .find(|m| m.date == day_str && mins >= m.start_minute - 30 && mins <= m.end_minute + 30)
            .map(|m| m.id.as_str())
    };
    use chrono::Timelike;
    let mut splits = Vec::new();
    let mut prev_mission: Option<&str> = None;
    for (idx, dt) in capture_dates.iter().enumerate() {
        let cur = mission_for(*dt);
        if let Some(cur_id) = cur {
            if let Some(prev_id) = prev_mission
                && prev_id != cur_id
            {
                splits.push(idx);
            }
            prev_mission = Some(cur_id);
        }
    }
    splits
}

fn stamp_mission_metadata(dst: &mut PhotoMetadata, mission: &PhotoMetadata) {
    if !mission.headline.trim().is_empty() {
        dst.headline = mission.headline.clone();
    }
    if !mission.description.trim().is_empty() {
        dst.description = mission.description.clone();
    }
    if !mission.location_created.city.trim().is_empty() {
        dst.location_created.city = mission.location_created.city.clone();
    }
    if !mission.location_created.state.trim().is_empty() {
        dst.location_created.state = mission.location_created.state.clone();
    }
    if !mission.location_created.country.trim().is_empty() {
        dst.location_created.country = mission.location_created.country.clone();
    }
    if !mission.location_created.country_code.trim().is_empty() {
        dst.location_created.country_code = mission.location_created.country_code.clone();
    }
    if !mission.location_created.sublocation.trim().is_empty() {
        dst.location_created.sublocation = mission.location_created.sublocation.clone();
    }
    if !mission.event.trim().is_empty() {
        dst.event = mission.event.clone();
    }
    if !mission.job_id.trim().is_empty() {
        dst.job_id = mission.job_id.clone();
    }
    if !mission.creators.is_empty() {
        dst.creators = mission.creators.clone();
    }
    if !mission.credit.trim().is_empty() {
        dst.credit = mission.credit.clone();
    }
    if !mission.copyright.trim().is_empty() {
        dst.copyright = mission.copyright.clone();
    }
    if !mission.instructions.trim().is_empty() {
        dst.instructions = mission.instructions.clone();
    }
    if let (Some(lat), Some(lon)) = (mission.gps_latitude, mission.gps_longitude) {
        dst.gps_latitude = Some(lat);
        dst.gps_longitude = Some(lon);
    }
    for kw in &mission.keywords {
        if !dst.keywords.iter().any(|k| k.eq_ignore_ascii_case(kw)) {
            dst.keywords.push(kw.clone());
        }
    }
    // Deliberately NEVER stamp `person_shown` during mission ingest!
}

fn ingest_single_file(
    src: &Path,
    config: &IngestConfig,
    seq: usize,
    template: Option<&MetadataTemplate>,
    mission_meta: Option<&PhotoMetadata>,
    custom_vars: &BTreeMap<String, String>,
    ledger: Option<&crate::import_ledger::LedgerIndex>,
) -> Result<IngestFileOutcome> {
    // Source identity for the import ledger, taken before a move removes the source.
    let source_quick_hash = crate::import_ledger::quick_hash_hex(src).ok();
    let source_size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    if config.skip_duplicates
        && let Some(ledger) = ledger
        && let Some(copy) = ledger.previous_copy(src, source_quick_hash.as_deref())
    {
        return Ok(IngestFileOutcome::SkippedDuplicate(copy));
    }
    let subfolder_uses_photo_meta = config.subfolder_pattern.contains('{');
    let need_meta = subfolder_uses_photo_meta
        || !config.rename_pattern.trim().is_empty()
        || template.is_some()
        || mission_meta.is_some();
    let bundle = if need_meta {
        Some(read_metadata(src))
    } else {
        None
    };

    let base_dest_dir = if let Some(ref b) = bundle {
        resolve_ingest_dest_dir_for_photo(config, src, &b.metadata, &b.technical, custom_vars, seq)
    } else {
        resolve_ingest_dest_dir(config, custom_vars)
    };
    let dest_dir = if config.separate_raw_jpeg_subfolders {
        base_dest_dir.join(if is_raw_path(src) { "RAW" } else { "JPEG" })
    } else {
        base_dest_dir
    };
    std::fs::create_dir_all(&dest_dir)
        .with_context(|| format!("create destination folder {}", dest_dir.display()))?;

    let target_name = if let Some(ref b) = bundle {
        resolve_ingest_filename(
            src,
            &config.rename_pattern,
            seq,
            &b.metadata,
            &b.technical,
            custom_vars,
        )
    } else {
        src.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("photo.jpg")
            .to_string()
    };

    let mut target_path = dest_dir.join(&target_name);
    if target_path.exists() {
        // Only skip as duplicate when either:
        // 1. On-disk file size + quick content checksum match directly, OR
        // 2. The destination folder's ingest fingerprint matches the source's pre-template
        //    size + quick content checksum (covers JPEG/PNG/TIFF/WebP whose embedded XMP grew
        //    when a Metadata Template was stamped during a prior ingest).
        // Never skip a different photo that merely shares a camera filename!
        if config.skip_duplicates
            && (files_match_quick_content(src, &target_path)
                || matches_ingested_source_fingerprint(&dest_dir, &target_name, src))
        {
            return Ok(IngestFileOutcome::SkippedDuplicate(target_path));
        }
        target_path = uniquify_path(&target_path);
    }

    // Compute source fingerprint & optional SHA-256 BEFORE moving/deleting `src`
    let src_fingerprint = compute_source_fingerprint(src);
    let src_hash = if config.verify_checksum {
        Some(sha256_file(src).with_context(|| format!("checksum source {}", src.display()))?)
    } else {
        None
    };

    let backup_roots = config.all_backup_roots();
    let has_post_steps =
        !backup_roots.is_empty() || mission_meta.is_some() || template.is_some();

    // In Move mode with backups or metadata stamping, keep `src` intact until all backup legs
    // and metadata writes have succeeded, then remove `src` at the end.
    let mut deferred_remove_src = false;
    match config.mode {
        IngestMode::Copy => {
            staged_copy_and_verify(src, &target_path, src_hash)?;
        }
        IngestMode::Move => {
            if has_post_steps {
                staged_copy_and_verify(src, &target_path, src_hash)?;
                deferred_remove_src = true;
            } else if std::fs::rename(src, &target_path).is_err() {
                staged_copy_and_verify(src, &target_path, src_hash)?;
                deferred_remove_src = true;
            }
        }
    }

    // Optional multi-backup verified copies (each leg staged + SHA-256 verified + atomically promoted, PR #147/#148)
    let mut backup_file_paths: Vec<PathBuf> = Vec::with_capacity(backup_roots.len());
    for backup_root in &backup_roots {
        let rel_sub = dest_dir
            .strip_prefix(&config.dest_root)
            .unwrap_or_else(|_| Path::new(""));
        let backup_dir = backup_root.join(rel_sub);
        std::fs::create_dir_all(&backup_dir)
            .with_context(|| format!("create backup folder {}", backup_dir.display()))?;
        let mut backup_file = backup_dir.join(
            target_path
                .file_name()
                .unwrap_or_else(|| std::ffi::OsStr::new(&target_name)),
        );
        if backup_file.exists() && !files_match_quick_content(&target_path, &backup_file) {
            backup_file = uniquify_path(&backup_file);
        }
        staged_copy_and_verify(&target_path, &backup_file, src_hash)
            .with_context(|| format!("backup copy -> {}", backup_file.display()))?;
        backup_file_paths.push(backup_file);
    }

    // Sync matching .xmp, .ext.xmp, and .edits.json sidecars if present next to source (including to backups!)
    let sidecar_pairs = [
        (
            crate::metadata::sidecar_xmp_path(src),
            crate::metadata::sidecar_xmp_path(&target_path),
            0u8,
        ),
        (
            crate::metadata::alt_sidecar_xmp_path(src),
            crate::metadata::alt_sidecar_xmp_path(&target_path),
            1u8,
        ),
        (
            crate::edits::EditSettings::sidecar_path(src),
            crate::edits::EditSettings::sidecar_path(&target_path),
            2u8,
        ),
    ];
    let mut deferred_remove_sidecars: Vec<PathBuf> = Vec::new();
    for (src_sc, dst_sc, kind) in sidecar_pairs {
        if src_sc.is_file() {
            for bpath in &backup_file_paths {
                let b_sc = match kind {
                    0 => crate::metadata::sidecar_xmp_path(bpath),
                    1 => crate::metadata::alt_sidecar_xmp_path(bpath),
                    _ => crate::edits::EditSettings::sidecar_path(bpath),
                };
                let _ = std::fs::copy(&src_sc, &b_sc);
            }
            match config.mode {
                IngestMode::Copy => {
                    let _ = std::fs::copy(&src_sc, &dst_sc);
                }
                IngestMode::Move => {
                    if deferred_remove_src {
                        if std::fs::copy(&src_sc, &dst_sc).is_ok() {
                            deferred_remove_sidecars.push(src_sc);
                        }
                    } else if std::fs::rename(&src_sc, &dst_sc).is_err()
                        && std::fs::copy(&src_sc, &dst_sc).is_ok()
                    {
                        let _ = std::fs::remove_file(&src_sc);
                    }
                }
            }
        }
    }

    // Stamp mission metadata (excluding person_shown) and/or metadata template if requested
    if mission_meta.is_some() || template.is_some() {
        let mut b = bundle.unwrap_or_else(|| read_metadata(&target_path));
        if let Some(mm) = mission_meta {
            stamp_mission_metadata(&mut b.metadata, mm);
        }
        if let Some(tpl) = template {
            tpl.apply_to(
                &mut b.metadata,
                &target_path,
                &b.technical,
                custom_vars,
                seq,
            );
        }
        if config.process_variables_on_import {
            crate::templates::resolve_metadata_in_place(
                &mut b.metadata,
                &target_path,
                &b.technical,
                custom_vars,
                seq,
            );
        }
        b.metadata.has_saved_metadata = true;
        write_metadata(&target_path, &b.metadata, b.edits.as_ref())
            .with_context(|| format!("apply metadata to {}", target_path.display()))?;
        // Mirror updated XMP sidecar to backup legs when present
        let primary_xmp = crate::metadata::sidecar_xmp_path(&target_path);
        if primary_xmp.is_file() {
            for bpath in &backup_file_paths {
                let _ = std::fs::copy(&primary_xmp, crate::metadata::sidecar_xmp_path(bpath));
            }
        }
        // Record pre-template source fingerprint so re-ingesting the same card skips duplicates
        // even though the embedded XMP changed the destination file's byte length.
        if let Some(final_name) = target_path.file_name().and_then(|s| s.to_str()) {
            record_ingested_source_fingerprint(&dest_dir, final_name, src_fingerprint);
        }
    }

    if deferred_remove_src {
        let _ = std::fs::remove_file(src);
        for sc in deferred_remove_sidecars {
            let _ = std::fs::remove_file(sc);
        }
    }

    // Record the finished copy so either app skips this card file next time.
    if let (Some(hash), Some(name)) = (&source_quick_hash, src.file_name()) {
        let entry = crate::import_ledger::entry_for(
            &name.to_string_lossy(),
            source_size,
            hash,
            &target_path,
            &config.dest_root,
        );
        if let Some(entry) = entry
            && let Err(err) = crate::import_ledger::append(&config.dest_root, &[entry])
        {
            eprintln!("Could not update the import ledger: {err}");
        }
    }

    Ok(IngestFileOutcome::Ingested(target_path))
}

/// Stage a copy beside `target`, optionally verify SHA-256 on the staged bytes, then atomically
/// promote via `rename` so cancellation or checksum mismatch never leaves partial files or
/// clobbers an existing destination.
fn staged_copy_and_verify(
    src: &Path,
    target: &Path,
    expected_hash: Option<[u8; 32]>,
) -> Result<()> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let fname = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("photo");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let staged = parent.join(format!(".{fname}.apa_ingest_{}_{nanos}.tmp", std::process::id()));

    if let Err(err) = std::fs::copy(src, &staged) {
        let _ = std::fs::remove_file(&staged);
        return Err(err).with_context(|| format!("stage copy {} -> {}", src.display(), staged.display()));
    }
    if let Some(expected) = expected_hash {
        let actual = match sha256_file(&staged) {
            Ok(h) => h,
            Err(err) => {
                let _ = std::fs::remove_file(&staged);
                return Err(err).with_context(|| format!("checksum staged {}", staged.display()));
            }
        };
        if actual != expected {
            let _ = std::fs::remove_file(&staged);
            return Err(anyhow!(
                "SHA-256 verification failed for {}",
                target.display()
            ));
        }
    }
    if let Err(err) = std::fs::rename(&staged, target) {
        let _ = std::fs::remove_file(&staged);
        return Err(err).with_context(|| format!("promote {} -> {}", staged.display(), target.display()));
    }
    Ok(())
}

/// Fast content-aware duplicate check: requires matching file size AND matching quick content
/// fingerprint (first 64 KiB + last 64 KiB for large files, or full bytes for <=128 KiB files).
pub fn files_match_quick_content(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    if !ma.is_file() || !mb.is_file() || ma.len() != mb.len() {
        return false;
    }
    let len = ma.len();
    match (quick_content_fingerprint(a, len), quick_content_fingerprint(b, len)) {
        (Ok(fa), Ok(fb)) => fa == fb,
        _ => false,
    }
}

fn quick_content_fingerprint(path: &Path, len: u64) -> Result<[u8; 32]> {
    const WINDOW: usize = 64 * 1024;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    h.update(&len.to_le_bytes());
    if len <= (WINDOW * 2) as u64 {
        let mut buf = Vec::with_capacity(len as usize);
        f.read_to_end(&mut buf)?;
        h.update(&buf);
    } else {
        let mut buf = vec![0u8; WINDOW];
        f.read_exact(&mut buf)?;
        h.update(&buf);
        f.seek(SeekFrom::End(-(WINDOW as i64)))?;
        f.read_exact(&mut buf)?;
        h.update(&buf);
    }
    Ok(h.finalize())
}

const INGEST_FINGERPRINTS_FILE: &str = ".apa_ingest_fingerprints.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SourceFingerprint {
    len: u64,
    quick_hash_hex: String,
}

fn compute_source_fingerprint(path: &Path) -> Option<SourceFingerprint> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    let digest = quick_content_fingerprint(path, len).ok()?;
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Some(SourceFingerprint {
        len,
        quick_hash_hex: hex,
    })
}

fn matches_ingested_source_fingerprint(dest_dir: &Path, target_name: &str, src: &Path) -> bool {
    let manifest_path = dest_dir.join(INGEST_FINGERPRINTS_FILE);
    let Ok(raw) = std::fs::read_to_string(&manifest_path) else {
        return false;
    };
    let Ok(map) = serde_json::from_str::<BTreeMap<String, SourceFingerprint>>(&raw) else {
        return false;
    };
    let Some(expected) = map.get(target_name) else {
        return false;
    };
    compute_source_fingerprint(src).as_ref() == Some(expected)
}

fn record_ingested_source_fingerprint(
    dest_dir: &Path,
    target_name: &str,
    fp: Option<SourceFingerprint>,
) {
    let Some(fp) = fp else {
        return;
    };
    let manifest_path = dest_dir.join(INGEST_FINGERPRINTS_FILE);
    let mut map: BTreeMap<String, SourceFingerprint> = match std::fs::read_to_string(&manifest_path) {
        Ok(raw) => match serde_json::from_str(&raw) {
            Ok(parsed) => parsed,
            Err(_) => {
                // Do not clobber a potentially recoverable corrupt manifest
                return;
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(_) => return,
    };
    map.insert(target_name.to_string(), fp);
    if let Ok(json) = serde_json::to_string_pretty(&map) {
        let _ = crate::metadata::jpeg::atomic_write(&manifest_path, json.as_bytes());
    }
}

fn uniquify_path(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("photo");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    for n in 2..10_000 {
        let candidate = if ext.is_empty() {
            parent.join(format!("{stem}_{n}"))
        } else {
            parent.join(format!("{stem}_{n}.{ext}"))
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    if ext.is_empty() {
        parent.join(format!("{stem}_{nanos}"))
    } else {
        parent.join(format!("{stem}_{nanos}.{ext}"))
    }
}

/// Streaming pure-Rust FIPS 180-4 SHA-256 file checksum (zero external dependencies).
pub fn sha256_file(path: &Path) -> Result<[u8; 32]> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize())
}

/// Pure-Rust FIPS 180-4 SHA-256 over an in-memory byte slice.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

/// Lowercase 64-character hex string for a 32-byte SHA-256 digest.
pub fn sha256_hex(digest: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub(crate) struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    pub(crate) fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    pub(crate) fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: [u8; 64] = data[..64].try_into().unwrap();
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub(crate) fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_bits;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = [0u8; 32];
        for (i, &w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::default_templates;

    #[test]
    fn ingest_copies_nested_card_folders_skips_duplicates_and_applies_template() {
        let base = std::env::temp_dir().join(format!(
            "apa_ingest_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let card = base.join("DCIM").join("100CANON");
        let dest = base.join("Library");
        std::fs::create_dir_all(&card).unwrap();
        std::fs::create_dir_all(&dest).unwrap();

        // Create two minimal PNGs on the simulated SD card
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([120, 140, 180]));
        img.save(card.join("IMG_0001.png")).unwrap();
        img.save(card.join("IMG_0002.png")).unwrap();

        let sources = scan_ingest_sources(&base.join("DCIM"), true);
        assert_eq!(sources.len(), 2);

        let mut vars = BTreeMap::new();
        vars.insert("event".to_string(), "OsloPress".to_string());
        vars.insert("agency".to_string(), "APA".to_string());

        let cfg = IngestConfig {
            source_dir: base.join("DCIM"),
            dest_root: dest.clone(),
            backup_root: None,
            subfolder_pattern: "2026_{event}".to_string(),
            rename_pattern: "press_{seq:3}".to_string(),
            start_sequence: 1,
            recursive: true,
            skip_duplicates: true,
            verify_checksum: true,
            mode: IngestMode::Copy,
            template_name: Some("Press / News Desk".to_string()),
            ..IngestConfig::default()
        };

        let tpl = default_templates().into_iter().next().unwrap();
        let s1 = run_ingest_batch(&cfg, &sources, Some(&tpl), &vars).unwrap();
        assert_eq!(s1.ingested, 2);
        assert_eq!(s1.skipped, 0);
        assert_eq!(s1.failed, 0);

        let f1 = s1.dest_dir.join("press_001.png");
        assert!(f1.is_file());
        let read_back = read_metadata(&f1);
        assert_eq!(read_back.metadata.headline, "OsloPress");
        assert_eq!(read_back.metadata.credit, "APA");

        // Re-running with skip_duplicates skips already-ingested files
        let s2 = run_ingest_batch(&cfg, &sources, None, &vars).unwrap();
        assert_eq!(s2.ingested, 0);
        assert_eq!(s2.skipped, 2);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sha256_matches_fips_vector_and_dual_backup_verifies_copies() {
        // FIPS 180-4 SHA-256 test vector for "abc"
        let mut h = Sha256::new();
        h.update(b"abc");
        let digest = h.finalize();
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let base = std::env::temp_dir().join(format!(
            "apa_ingest_backup_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let card = base.join("CARD");
        let dest = base.join("Primary");
        let backup = base.join("Backup");
        std::fs::create_dir_all(&card).unwrap();
        let img = image::RgbImage::from_pixel(6, 6, image::Rgb([200, 100, 50]));
        let src_file = card.join("SHOT_01.png");
        img.save(&src_file).unwrap();

        let cfg = IngestConfig {
            source_dir: card.clone(),
            dest_root: dest.clone(),
            backup_root: Some(backup.clone()),
            subfolder_pattern: "Job".to_string(),
            rename_pattern: "{filenameNoExt}".to_string(),
            start_sequence: 1,
            recursive: false,
            skip_duplicates: true,
            verify_checksum: true,
            mode: IngestMode::Copy,
            template_name: None,
            ..IngestConfig::default()
        };
        let summary = run_ingest_batch(&cfg, &[src_file.clone()], None, &BTreeMap::new()).unwrap();
        assert_eq!(summary.ingested, 1);
        assert_eq!(summary.failed, 0);
        let primary_out = dest.join("Job").join("SHOT_01.png");
        let backup_out = backup.join("Job").join("SHOT_01.png");
        assert!(primary_out.is_file());
        assert!(backup_out.is_file());
        assert_eq!(
            sha256_file(&src_file).unwrap(),
            sha256_file(&primary_out).unwrap()
        );
        assert_eq!(
            sha256_file(&src_file).unwrap(),
            sha256_file(&backup_out).unwrap()
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ingest_duplicate_check_never_skips_different_photo_with_same_filename() {
        let base = std::env::temp_dir().join(format!(
            "apa_ingest_collision_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let card_a = base.join("CardA");
        let card_b = base.join("CardB");
        let dest = base.join("Dest");
        std::fs::create_dir_all(&card_a).unwrap();
        std::fs::create_dir_all(&card_b).unwrap();

        let img_a = image::RgbImage::from_pixel(12, 12, image::Rgb([220, 40, 40]));
        let img_b = image::RgbImage::from_pixel(12, 12, image::Rgb([40, 40, 220]));
        let file_a = card_a.join("IMG_0001.png");
        let file_b = card_b.join("IMG_0001.png");
        img_a.save(&file_a).unwrap();
        img_b.save(&file_b).unwrap();

        let cfg = IngestConfig {
            source_dir: card_a.clone(),
            dest_root: dest.clone(),
            subfolder_pattern: "2026-12-19_Match".to_string(),
            rename_pattern: String::new(),
            skip_duplicates: true,
            verify_checksum: true,
            ..IngestConfig::default()
        };

        // 1. Ingest Card A
        let s1 = run_ingest_batch(&cfg, &[file_a.clone()], None, &BTreeMap::new()).unwrap();
        assert_eq!(s1.ingested, 1);
        assert_eq!(s1.skipped, 0);

        // 2. Re-ingest identical Card A file -> must skip as true duplicate
        let s2 = run_ingest_batch(&cfg, &[file_a.clone()], None, &BTreeMap::new()).unwrap();
        assert_eq!(s2.ingested, 0);
        assert_eq!(s2.skipped, 1);

        // 3. Ingest Card B file with SAME filename but DIFFERENT pixels -> must uniquify, NOT skip!
        let s3 = run_ingest_batch(&cfg, &[file_b.clone()], None, &BTreeMap::new()).unwrap();
        assert_eq!(s3.ingested, 1);
        assert_eq!(s3.skipped, 0);
        assert!(dest.join("2026-12-19_Match").join("IMG_0001.png").is_file());
        assert!(dest.join("2026-12-19_Match").join("IMG_0001_2.png").is_file());

        // 4. Same-date folder discovery finds the folder
        let found = find_matching_date_folders(&dest, "2026-12-19");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0], dest.join("2026-12-19_Match"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ingest_with_mission_stamps_metadata_without_person_shown_and_tracks_folders() {
        let base = std::env::temp_dir().join(format!(
            "apa_ingest_mission_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let card = base.join("CARD");
        let dest = base.join("Library");
        std::fs::create_dir_all(&card).unwrap();
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([90, 120, 150]));
        let src_file = card.join("PRESS_01.png");
        img.save(&src_file).unwrap();

        let mut mission = crate::planning::PlannedMission::default();
        mission.title = "Parliament Briefing".to_string();
        mission.metadata.headline = "Parliament Briefing".to_string();
        mission.metadata.location_created.city = "Oslo".to_string();
        mission.metadata.keywords = vec!["Politics".to_string()];
        mission.metadata.person_shown = vec!["Should Not Stamp".to_string()];
        let effective = mission.effective_metadata_for_ingest();

        let cfg = IngestConfig {
            source_dir: card.clone(),
            dest_root: dest.clone(),
            subfolder_pattern: "2026-12-22_Parliament".to_string(),
            rename_pattern: String::new(),
            ..IngestConfig::default()
        };
        let cancel = AtomicBool::new(false);
        let summary = run_ingest_batch_with_mission(
            &cfg,
            &[src_file],
            None,
            Some(&effective),
            &BTreeMap::new(),
            &cancel,
        )
        .unwrap();
        assert_eq!(summary.ingested, 1);
        assert_eq!(summary.imported_folders.len(), 1);
        assert_eq!(summary.imported_folders[0], dest.join("2026-12-22_Parliament"));

        let read_back = read_metadata(&summary.ingested_paths[0]);
        assert_eq!(read_back.metadata.headline, "Parliament Briefing");
        assert_eq!(read_back.metadata.location_created.city, "Oslo");
        assert!(read_back.metadata.person_shown.is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mission_suggested_split_boundaries_detects_cross_mission_transition() {
        let mut m1 = crate::planning::PlannedMission::default();
        m1.id = "m1".to_string();
        m1.date = "2026-12-22".to_string();
        m1.start_minute = 9 * 60;
        m1.end_minute = 11 * 60;

        let mut m2 = crate::planning::PlannedMission::default();
        m2.id = "m2".to_string();
        m2.date = "2026-12-22".to_string();
        m2.start_minute = 14 * 60;
        m2.end_minute = 16 * 60;

        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let times = vec![
            d.and_hms_opt(9, 15, 0).unwrap(),
            d.and_hms_opt(10, 30, 0).unwrap(),
            d.and_hms_opt(14, 10, 0).unwrap(),
            d.and_hms_opt(15, 0, 0).unwrap(),
        ];
        let splits = mission_suggested_split_boundaries(&times, &[&m1, &m2]);
        assert_eq!(splits, vec![2]);
    }

    #[test]
    fn multi_source_scan_deduplicates_and_multi_backup_roots_collect_cleanly() {
        let base = std::env::temp_dir().join(format!(
            "apa_multi_src_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let card1 = base.join("CARD1");
        let card2 = base.join("CARD2");
        std::fs::create_dir_all(&card1).unwrap();
        std::fs::create_dir_all(&card2).unwrap();
        std::fs::write(card1.join("A001.jpg"), b"a").unwrap();
        std::fs::write(card2.join("B001.jpg"), b"b").unwrap();

        let cfg = IngestConfig {
            source_dir: card1.clone(),
            extra_source_dirs: vec![card2.clone(), card1.clone()],
            backup_root: Some(base.join("BAK1")),
            extra_backup_roots: vec![base.join("BAK2"), base.join("BAK1")],
            ..IngestConfig::default()
        };
        assert_eq!(cfg.all_source_dirs().len(), 2);
        assert_eq!(cfg.all_backup_roots().len(), 2);
        let scanned = scan_all_ingest_sources(&cfg);
        assert_eq!(scanned.len(), 2);

        // Verify separate RAW/ and JPEG/ subfolder routing (including backup root mirroring)
        let split_src = base.join("SPLIT_CARD");
        let split_dst = base.join("SPLIT_DST");
        let split_bak = base.join("SPLIT_BAK");
        std::fs::create_dir_all(&split_src).unwrap();
        std::fs::write(split_src.join("DSC001.ARW"), b"rawbytes").unwrap();
        std::fs::write(split_src.join("DSC001.JPG"), b"jpgbytes").unwrap();
        let split_cfg = IngestConfig {
            source_dir: split_src,
            dest_root: split_dst.clone(),
            backup_root: Some(split_bak.clone()),
            subfolder_pattern: "ShootA".to_string(),
            separate_raw_jpeg_subfolders: true,
            ..IngestConfig::default()
        };
        let split_sources = scan_all_ingest_sources(&split_cfg);
        let cancel = AtomicBool::new(false);
        let summary = run_ingest_batch_with_mission(
            &split_cfg,
            &split_sources,
            None,
            None,
            &BTreeMap::new(),
            &cancel,
        )
        .unwrap();
        assert_eq!(summary.ingested, 2);
        assert!(split_dst.join("ShootA/RAW/DSC001.ARW").is_file());
        assert!(split_dst.join("ShootA/JPEG/DSC001.JPG").is_file());
        assert!(split_bak.join("ShootA/RAW/DSC001.ARW").is_file());
        assert!(split_bak.join("ShootA/JPEG/DSC001.JPG").is_file());

        let _ = std::fs::remove_dir_all(&base);
    }
}
