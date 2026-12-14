use crate::decoder::is_supported_photo;
use crate::metadata::{PhotoMetadata, TechnicalMeta, read_metadata, write_metadata};
use crate::rename::sanitize_filename_stem;
use crate::templates::{MetadataTemplate, VariableContext, resolve_variables};
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
pub struct IngestConfig {
    pub source_dir: PathBuf,
    pub dest_root: PathBuf,
    /// Optional subfolder template under `dest_root`, e.g. `{date:YYYY-MM-DD}_{event}`.
    pub subfolder_pattern: String,
    /// Optional filename stem template (empty = preserve original filename).
    pub rename_pattern: String,
    pub start_sequence: usize,
    pub recursive: bool,
    pub skip_duplicates: bool,
    pub mode: IngestMode,
    pub template_name: Option<String>,
}

impl Default for IngestConfig {
    fn default() -> Self {
        let dest_root = dirs::picture_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            source_dir: PathBuf::new(),
            dest_root,
            subfolder_pattern: "{date:YYYY-MM-DD}".to_string(),
            rename_pattern: String::new(),
            start_sequence: 1,
            recursive: true,
            skip_duplicates: true,
            mode: IngestMode::Copy,
            template_name: None,
        }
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
    pub dest_dir: PathBuf,
    pub errors: Vec<String>,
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
pub fn run_ingest_batch(
    config: &IngestConfig,
    sources: &[PathBuf],
    template: Option<&MetadataTemplate>,
    custom_vars: &BTreeMap<String, String>,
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

    for src in sources {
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
        match ingest_single_file(src, config, seq, template, custom_vars) {
            Ok(IngestFileOutcome::Ingested(p)) => {
                if first_real_dest.is_none()
                    && let Some(parent) = p.parent()
                {
                    first_real_dest = Some(parent.to_path_buf());
                }
                summary.ingested += 1;
            }
            Ok(IngestFileOutcome::SkippedDuplicate(_)) => summary.skipped += 1,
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

fn ingest_single_file(
    src: &Path,
    config: &IngestConfig,
    seq: usize,
    template: Option<&MetadataTemplate>,
    custom_vars: &BTreeMap<String, String>,
) -> Result<IngestFileOutcome> {
    let subfolder_uses_photo_meta = config.subfolder_pattern.contains('{');
    let need_meta =
        subfolder_uses_photo_meta || !config.rename_pattern.trim().is_empty() || template.is_some();
    let bundle = if need_meta {
        Some(read_metadata(src))
    } else {
        None
    };

    let dest_dir = if let Some(ref b) = bundle {
        resolve_ingest_dest_dir_for_photo(config, src, &b.metadata, &b.technical, custom_vars, seq)
    } else {
        resolve_ingest_dest_dir(config, custom_vars)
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
        if config.skip_duplicates {
            return Ok(IngestFileOutcome::SkippedDuplicate(target_path));
        }
        target_path = uniquify_path(&target_path);
    }

    // Copy or move primary file
    match config.mode {
        IngestMode::Copy => {
            std::fs::copy(src, &target_path).with_context(|| {
                format!("copy {} -> {}", src.display(), target_path.display())
            })?;
        }
        IngestMode::Move => {
            if std::fs::rename(src, &target_path).is_err() {
                std::fs::copy(src, &target_path).with_context(|| {
                    format!("cross-device copy {} -> {}", src.display(), target_path.display())
                })?;
                let _ = std::fs::remove_file(src);
            }
        }
    }

    // Sync matching .xmp, .ext.xmp, and .edits.json sidecars if present next to source
    let sidecar_pairs = [
        (
            crate::metadata::sidecar_xmp_path(src),
            crate::metadata::sidecar_xmp_path(&target_path),
        ),
        (
            crate::metadata::alt_sidecar_xmp_path(src),
            crate::metadata::alt_sidecar_xmp_path(&target_path),
        ),
        (
            crate::edits::EditSettings::sidecar_path(src),
            crate::edits::EditSettings::sidecar_path(&target_path),
        ),
    ];
    for (src_sc, dst_sc) in sidecar_pairs {
        if src_sc.is_file() {
            match config.mode {
                IngestMode::Copy => {
                    let _ = std::fs::copy(&src_sc, &dst_sc);
                }
                IngestMode::Move => {
                    if std::fs::rename(&src_sc, &dst_sc).is_err()
                        && std::fs::copy(&src_sc, &dst_sc).is_ok()
                    {
                        let _ = std::fs::remove_file(&src_sc);
                    }
                }
            }
        }
    }

    // Stamp metadata template if requested
    if let Some(tpl) = template {
        let mut b = bundle.unwrap_or_else(|| read_metadata(&target_path));
        tpl.apply_to(
            &mut b.metadata,
            &target_path,
            &b.technical,
            custom_vars,
            seq,
        );
        b.metadata.has_saved_metadata = true;
        write_metadata(&target_path, &b.metadata, b.edits.as_ref())
            .with_context(|| format!("apply template to {}", target_path.display()))?;
    }

    Ok(IngestFileOutcome::Ingested(target_path))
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
    path.to_path_buf()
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
            subfolder_pattern: "2026_{event}".to_string(),
            rename_pattern: "press_{seq:3}".to_string(),
            start_sequence: 1,
            recursive: true,
            skip_duplicates: true,
            mode: IngestMode::Copy,
            template_name: Some("Press / News Desk".to_string()),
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
}
