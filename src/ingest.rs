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
#[serde(default)]
pub struct IngestConfig {
    pub source_dir: PathBuf,
    pub dest_root: PathBuf,
    /// Optional secondary backup root written & checksum-verified in the same pass.
    pub backup_root: Option<PathBuf>,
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
}

impl Default for IngestConfig {
    fn default() -> Self {
        let dest_root = dirs::picture_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            source_dir: PathBuf::new(),
            dest_root,
            backup_root: None,
            subfolder_pattern: "{date:YYYY-MM-DD}".to_string(),
            rename_pattern: String::new(),
            start_sequence: 1,
            recursive: true,
            skip_duplicates: true,
            verify_checksum: true,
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

/// Resolve the preview destination directory using a real sample photo's EXIF/metadata when available
/// (falling back to empty metadata if no sample photo has been scanned yet).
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

    // Copy or move primary file with optional SHA-256 verification before releasing source
    let src_hash = if config.verify_checksum {
        Some(sha256_file(src).with_context(|| format!("checksum source {}", src.display()))?)
    } else {
        None
    };

    match config.mode {
        IngestMode::Copy => {
            std::fs::copy(src, &target_path).with_context(|| {
                format!("copy {} -> {}", src.display(), target_path.display())
            })?;
            if let Some(expected) = src_hash {
                let actual = sha256_file(&target_path)
                    .with_context(|| format!("checksum copy {}", target_path.display()))?;
                if actual != expected {
                    let _ = std::fs::remove_file(&target_path);
                    return Err(anyhow!(
                        "SHA-256 verification failed for {}",
                        target_path.display()
                    ));
                }
            }
        }
        IngestMode::Move => {
            if std::fs::rename(src, &target_path).is_err() {
                std::fs::copy(src, &target_path).with_context(|| {
                    format!("cross-device copy {} -> {}", src.display(), target_path.display())
                })?;
                if let Some(expected) = src_hash {
                    let actual = sha256_file(&target_path)
                        .with_context(|| format!("checksum moved copy {}", target_path.display()))?;
                    if actual != expected {
                        let _ = std::fs::remove_file(&target_path);
                        return Err(anyhow!(
                            "SHA-256 verification failed for {}; source preserved",
                            target_path.display()
                        ));
                    }
                }
                let _ = std::fs::remove_file(src);
            }
        }
    }

    // Optional dual-destination verified backup copy
    if let Some(ref backup_root) = config.backup_root
        && !backup_root.as_os_str().is_empty()
    {
        let rel_sub = dest_dir
            .strip_prefix(&config.dest_root)
            .unwrap_or_else(|_| Path::new(""));
        let backup_dir = backup_root.join(rel_sub);
        std::fs::create_dir_all(&backup_dir)
            .with_context(|| format!("create backup folder {}", backup_dir.display()))?;
        let backup_file = backup_dir.join(
            target_path
                .file_name()
                .unwrap_or_else(|| std::ffi::OsStr::new(&target_name)),
        );
        std::fs::copy(&target_path, &backup_file).with_context(|| {
            format!("backup copy {} -> {}", target_path.display(), backup_file.display())
        })?;
        if let Some(expected) = src_hash {
            let b_hash = sha256_file(&backup_file)
                .with_context(|| format!("checksum backup {}", backup_file.display()))?;
            if b_hash != expected {
                let _ = std::fs::remove_file(&backup_file);
                return Err(anyhow!(
                    "SHA-256 verification failed for backup {}",
                    backup_file.display()
                ));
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

struct Sha256 {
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

    fn new() -> Self {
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

    fn update(&mut self, mut data: &[u8]) {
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

    fn finalize(mut self) -> [u8; 32] {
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
}
