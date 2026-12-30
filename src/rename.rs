use crate::decoder::{PhotoEntry, is_raw_path};
use crate::edits::EditSettings;
use crate::metadata::{PhotoMetadata, TechnicalMeta, alt_sidecar_xmp_path, sidecar_xmp_path};
use crate::templates::{VariableContext, app_config_dir, resolve_variables};
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Case transformation applied to the renamed filename stem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RenameCase {
    #[default]
    Keep,
    Lower,
    Upper,
    Title,
}

impl RenameCase {
    pub const ALL: [RenameCase; 4] = [Self::Keep, Self::Lower, Self::Upper, Self::Title];

    pub fn label(self) -> &'static str {
        match self {
            Self::Keep => "Keep",
            Self::Lower => "lower",
            Self::Upper => "UPPER",
            Self::Title => "Title",
        }
    }

    pub fn apply(self, s: &str) -> String {
        match self {
            Self::Keep => s.to_string(),
            Self::Lower => s.to_lowercase(),
            Self::Upper => s.to_uppercase(),
            Self::Title => {
                let mut out = String::with_capacity(s.len());
                let mut cap_next = true;
                for ch in s.chars() {
                    if ch == '_' || ch == '-' || ch == ' ' || ch == '.' {
                        cap_next = true;
                        out.push(ch);
                    } else if cap_next {
                        for uc in ch.to_uppercase() {
                            out.push(uc);
                        }
                        cap_next = false;
                    } else {
                        for lc in ch.to_lowercase() {
                            out.push(lc);
                        }
                    }
                }
                out
            }
        }
    }
}

/// Reusable Batch Rename recipe stored in `rename_recipes.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RenameRecipe {
    pub name: String,
    pub pattern: String,
    pub start_seq: usize,
    pub find: String,
    pub replace: String,
    pub case_mode: RenameCase,
    pub include_linked_pairs: bool,
}

impl Default for RenameRecipe {
    fn default() -> Self {
        Self {
            name: "Date + Event + Seq".to_string(),
            pattern: "{dateCaptured:YYYYMMDD}_{event}_{seq:3}".to_string(),
            start_seq: 1,
            find: String::new(),
            replace: String::new(),
            case_mode: RenameCase::Keep,
            include_linked_pairs: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkedFileKind {
    XmpSidecar,
    AltXmpSidecar,
    EditsSidecar,
    PairedPhoto,
}

/// An accompanying file (XMP sidecar, legacy edits sidecar, or RAW+JPEG pair)
/// that moves automatically when its parent photo is renamed.
#[derive(Debug, Clone)]
pub struct LinkedFileRename {
    pub original: PathBuf,
    pub target: PathBuf,
    pub kind: LinkedFileKind,
}

/// Computed rename action for a single photo in a batch preview.
#[derive(Debug, Clone)]
pub struct RenamePlanItem {
    pub photo_index: usize,
    pub original: PathBuf,
    pub target: PathBuf,
    pub linked: Vec<LinkedFileRename>,
    pub changed: bool,
}

/// Result record returned after executing a batch rename so UI caches can remap paths cleanly.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ExecutedRename {
    pub photo_index: usize,
    pub old_path: PathBuf,
    pub new_path: PathBuf,
    pub linked_count: usize,
}

/// Sanitize a candidate filename stem so it is safe on both macOS and Linux (and Windows).
pub fn sanitize_filename_stem(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_sep = false;
    for ch in raw.trim().chars() {
        let forbidden = matches!(
            ch,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
        ) || ch.is_control();
        if forbidden || ch == ' ' {
            if !last_sep && !out.is_empty() {
                out.push('_');
                last_sep = true;
            }
        } else {
            out.push(ch);
            last_sep = ch == '_';
        }
    }
    let trimmed = out.trim_matches(|c| c == '.' || c == '_' || c == ' ');
    if trimmed.is_empty() {
        "photo".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Build a collision-free preview plan for renaming `selected_indices` using `recipe`.
pub fn build_rename_plan(
    photos: &[PhotoEntry],
    selected_indices: &[usize],
    metadata_map: &HashMap<PathBuf, PhotoMetadata>,
    technical_map: &HashMap<PathBuf, TechnicalMeta>,
    custom_vars: &BTreeMap<String, String>,
    recipe: &RenameRecipe,
) -> Vec<RenamePlanItem> {
    let selected_paths: HashSet<PathBuf> = selected_indices
        .iter()
        .filter_map(|&idx| photos.get(idx).map(|e| e.path.clone()))
        .collect();
    let selected_paths_lower: HashSet<String> = selected_paths
        .iter()
        .map(|p| p.to_string_lossy().to_ascii_lowercase())
        .collect();

    // Track claimed target paths (case-insensitively for macOS/Windows safety),
    // including sidecar targets so distinct sidecars can never silently overwrite each other.
    let mut claimed: HashSet<String> = HashSet::new();
    let mut batch_source_sidecars_lower: HashSet<String> = HashSet::new();
    for p in &selected_paths {
        for sc in [
            sidecar_xmp_path(p),
            alt_sidecar_xmp_path(p),
            EditSettings::sidecar_path(p),
        ] {
            if sc.exists() {
                batch_source_sidecars_lower.insert(sc.to_string_lossy().to_ascii_lowercase());
            }
        }
    }
    let mut plan = Vec::with_capacity(selected_indices.len());

    // Pre-index sibling photos by (parent_dir, lowercase_stem) for fast RAW+JPEG pair lookup
    let mut siblings_by_stem: HashMap<(PathBuf, String), Vec<PathBuf>> = HashMap::new();
    if recipe.include_linked_pairs {
        for entry in photos {
            if let (Some(parent), Some(stem)) = (
                entry.path.parent().map(PathBuf::from),
                entry.path.file_stem().and_then(|s| s.to_str()),
            ) {
                siblings_by_stem
                    .entry((parent, stem.to_ascii_lowercase()))
                    .or_default()
                    .push(entry.path.clone());
            }
        }
    }

    let mut claimed_linked_sources: HashSet<PathBuf> = HashSet::new();
    let mut pair_seq: HashMap<(PathBuf, String), usize> = HashMap::new();
    let mut next_seq = recipe.start_seq;

    for &idx in selected_indices {
        let Some(entry) = photos.get(idx) else {
            continue;
        };
        let Some(parent) = entry.path.parent() else {
            continue;
        };
        let ext = entry
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");

        let meta = metadata_map
            .get(&entry.path)
            .cloned()
            .unwrap_or_default();
        let tech = technical_map
            .get(&entry.path)
            .cloned()
            .unwrap_or_default();

        // Keep RAW+JPEG pairs that are both selected on the same sequence number
        let stem_key = (
            parent.to_path_buf(),
            entry
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase(),
        );
        let seq = if recipe.include_linked_pairs {
            *pair_seq.entry(stem_key).or_insert_with(|| {
                let s = next_seq;
                next_seq = next_seq.saturating_add(1);
                s
            })
        } else {
            let s = next_seq;
            next_seq = next_seq.saturating_add(1);
            s
        };
        let ctx = VariableContext {
            photo_path: &entry.path,
            metadata: &meta,
            technical: &tech,
            custom_vars,
            sequence_index: seq,
        };

        let mut stem = if recipe.pattern.trim().is_empty() {
            entry
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("photo")
                .to_string()
        } else {
            resolve_variables(&recipe.pattern, &ctx)
        };

        if !recipe.find.is_empty() {
            stem = stem.replace(&recipe.find, &recipe.replace);
        }
        stem = recipe.case_mode.apply(&stem);
        let base_stem = sanitize_filename_stem(&stem);

        // Determine which sidecars belong to this entry and haven't already been claimed
        // (e.g. by the first photo of a selected RAW+JPEG pair sharing `<stem>.xmp`).
        let xmp_src = sidecar_xmp_path(&entry.path);
        let will_move_xmp = xmp_src.exists() && !claimed_linked_sources.contains(&xmp_src);
        let alt_xmp_src = alt_sidecar_xmp_path(&entry.path);
        let will_move_alt_xmp =
            alt_xmp_src.exists() && !claimed_linked_sources.contains(&alt_xmp_src);
        let ed_src = EditSettings::sidecar_path(&entry.path);
        let will_move_ed = ed_src.exists() && !claimed_linked_sources.contains(&ed_src);

        // Deduplicate against already-claimed targets and unrelated files/sidecars on disk
        let mut candidate_stem = base_stem.clone();
        let mut suffix = 2usize;
        let target = loop {
            let fname = if ext.is_empty() {
                candidate_stem.clone()
            } else {
                format!("{candidate_stem}.{ext}")
            };
            let cand = parent.join(&fname);
            let key = cand.to_string_lossy().to_ascii_lowercase();
            let exists_outside_batch =
                cand.exists() && cand != entry.path && !selected_paths_lower.contains(&key);

            let mut sidecar_conflict = false;
            let sidecar_checks = [
                (will_move_xmp, &xmp_src, sidecar_xmp_path(&cand)),
                (will_move_alt_xmp, &alt_xmp_src, alt_sidecar_xmp_path(&cand)),
                (will_move_ed, &ed_src, EditSettings::sidecar_path(&cand)),
            ];
            for (will_move, sc_src, sc_dst) in &sidecar_checks {
                if !*will_move {
                    continue;
                }
                let sc_key = sc_dst.to_string_lossy().to_ascii_lowercase();
                let sc_exists_outside = sc_dst.exists()
                    && sc_dst != *sc_src
                    && !batch_source_sidecars_lower.contains(&sc_key);
                if claimed.contains(&sc_key) || sc_exists_outside {
                    sidecar_conflict = true;
                    break;
                }
            }

            if !claimed.contains(&key) && !exists_outside_batch && !sidecar_conflict {
                claimed.insert(key);
                for (will_move, _, sc_dst) in &sidecar_checks {
                    if *will_move {
                        claimed.insert(sc_dst.to_string_lossy().to_ascii_lowercase());
                    }
                }
                break cand;
            }
            candidate_stem = format!("{base_stem}_{suffix}");
            suffix += 1;
        };

        let changed = target != entry.path;
        let mut linked = Vec::new();

        if changed {
            // 1. Standard `.xmp` sidecar
            if will_move_xmp && claimed_linked_sources.insert(xmp_src.clone()) {
                let xmp_dst = sidecar_xmp_path(&target);
                if xmp_dst != xmp_src {
                    linked.push(LinkedFileRename {
                        original: xmp_src,
                        target: xmp_dst,
                        kind: LinkedFileKind::XmpSidecar,
                    });
                }
            }

            // 2. Alternate `.ext.xmp` sidecar
            if will_move_alt_xmp && claimed_linked_sources.insert(alt_xmp_src.clone()) {
                let alt_xmp_dst = alt_sidecar_xmp_path(&target);
                if alt_xmp_dst != alt_xmp_src {
                    linked.push(LinkedFileRename {
                        original: alt_xmp_src,
                        target: alt_xmp_dst,
                        kind: LinkedFileKind::AltXmpSidecar,
                    });
                }
            }

            // 3. Legacy `.edits.json` sidecar
            if will_move_ed && claimed_linked_sources.insert(ed_src.clone()) {
                let ed_dst = EditSettings::sidecar_path(&target);
                if ed_dst != ed_src {
                    linked.push(LinkedFileRename {
                        original: ed_src,
                        target: ed_dst,
                        kind: LinkedFileKind::EditsSidecar,
                    });
                }
            }

            // 4. Linked RAW+JPEG pair (if unselected sibling shares exact same stem)
            if recipe.include_linked_pairs
                && let Some(orig_stem) = entry.path.file_stem().and_then(|s| s.to_str())
                && let Some(siblings) =
                    siblings_by_stem.get(&(parent.to_path_buf(), orig_stem.to_ascii_lowercase()))
            {
                let is_self_raw = is_raw_path(&entry.path);
                for sib in siblings {
                    if sib == &entry.path
                        || selected_paths.contains(sib)
                        || is_raw_path(sib) == is_self_raw
                    {
                        continue;
                    }
                    if !claimed_linked_sources.insert(sib.clone()) {
                        continue;
                    }
                    let sib_ext = sib.extension().and_then(|e| e.to_str()).unwrap_or("");
                    let sib_dst = if sib_ext.is_empty() {
                        parent.join(&candidate_stem)
                    } else {
                        parent.join(format!("{candidate_stem}.{sib_ext}"))
                    };
                    let sib_key = sib_dst.to_string_lossy().to_ascii_lowercase();
                    let sib_exists_outside = sib_dst.exists()
                        && sib_dst != *sib
                        && !selected_paths_lower.contains(&sib_key);
                    if sib_dst != *sib && !sib_exists_outside && !claimed.contains(&sib_key) {
                        claimed.insert(sib_key);
                        linked.push(LinkedFileRename {
                            original: sib.clone(),
                            target: sib_dst.clone(),
                            kind: LinkedFileKind::PairedPhoto,
                        });
                        // Also move the paired photo's own `.ext.xmp` and `.edits.json` sidecars
                        for (sc_src, sc_dst, sc_kind) in [
                            (
                                alt_sidecar_xmp_path(sib),
                                alt_sidecar_xmp_path(&sib_dst),
                                LinkedFileKind::AltXmpSidecar,
                            ),
                            (
                                EditSettings::sidecar_path(sib),
                                EditSettings::sidecar_path(&sib_dst),
                                LinkedFileKind::EditsSidecar,
                            ),
                        ] {
                            let sc_key = sc_dst.to_string_lossy().to_ascii_lowercase();
                            if sc_src.exists()
                                && sc_dst != sc_src
                                && !sc_dst.exists()
                                && !claimed.contains(&sc_key)
                                && claimed_linked_sources.insert(sc_src.clone())
                            {
                                claimed.insert(sc_key);
                                linked.push(LinkedFileRename {
                                    original: sc_src,
                                    target: sc_dst,
                                    kind: sc_kind,
                                });
                            }
                        }
                    }
                }
            }
        }

        plan.push(RenamePlanItem {
            photo_index: idx,
            original: entry.path.clone(),
            target,
            linked,
            changed,
        });
    }

    plan
}

/// Takes the cross-process `folder:` reservation (exclusive) for every folder a rename touches,
/// in sorted order so two renamers can't deadlock. Waits while SwiftUI holds the folder.
fn reserve_rename_folders(
    ops: &[(PathBuf, PathBuf)],
) -> Result<Vec<crate::reservation_lock::ReservationLease>> {
    if cfg!(not(unix)) {
        return Ok(Vec::new());
    }
    // Key by the canonical reservation path so two spellings of one folder (symlinks, `..`)
    // don't make this process wait on its own lock.
    let mut folders: Vec<(String, PathBuf)> = ops
        .iter()
        .flat_map(|(src, dst)| [src.parent(), dst.parent()])
        .flatten()
        .filter(|p| p.is_absolute())
        .filter_map(|p| {
            crate::reservation_lock::canonical_path(p)
                .ok()
                .map(|key| (key, p.to_path_buf()))
        })
        .collect();
    folders.sort_by(|a, b| a.0.cmp(&b.0));
    folders.dedup_by(|a, b| a.0 == b.0);
    folders
        .iter()
        .map(|(_, folder)| folder)
        .map(|folder| {
            crate::reservation_lock::acquire_folder_waiting(
                folder,
                std::time::Duration::from_secs(10),
            )
            .map_err(|err| anyhow!("{err}"))
        })
        .collect()
}

/// Execute a batch rename plan using a two-phase temporary rename strategy with rollback,
/// preventing cyclic swaps or partial renames from clobbering files.
pub fn execute_rename_plan(plan: &[RenamePlanItem]) -> Result<Vec<ExecutedRename>> {
    // Flatten all file moves (main photos + linked sidecars/pairs)
    let mut ops: Vec<(PathBuf, PathBuf)> = Vec::new();
    for item in plan {
        if !item.changed {
            continue;
        }
        ops.push((item.original.clone(), item.target.clone()));
        for l in &item.linked {
            if l.original != l.target && l.original.exists() {
                ops.push((l.original.clone(), l.target.clone()));
            }
        }
    }

    if ops.is_empty() {
        return Ok(Vec::new());
    }

    // SwiftUI's BatchRename holds the `folder:` reservation exclusively while it moves files,
    // so neither app (nor the MCP helper) writes a sidecar into a half-renamed folder.
    let _folder_leases = reserve_rename_folders(&ops)?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Phase 1: move every source to a unique temporary path in the same directory
    let mut staged: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::with_capacity(ops.len()); // (orig, temp, final)
    for (i, (src, dst)) in ops.iter().enumerate() {
        let parent = src
            .parent()
            .ok_or_else(|| anyhow!("missing parent directory for {}", src.display()))?;
        let fname = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        let tmp = parent.join(format!(".apa_rename_{stamp}_{i}_{fname}"));

        if let Err(err) = std::fs::rename(src, &tmp) {
            // Roll back all phase-1 moves
            for (orig, staged_tmp, _) in staged.iter().rev() {
                let _ = std::fs::rename(staged_tmp, orig);
            }
            return Err(err).with_context(|| format!("stage rename {}", src.display()));
        }
        staged.push((src.clone(), tmp, dst.clone()));
    }

    // Phase 2: move every temporary path to its final destination
    let mut completed: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::with_capacity(staged.len()); // (orig, temp, final)
    for (orig, tmp, dst) in &staged {
        if let Err(err) = std::fs::rename(tmp, dst) {
            // Roll back completed phase-2 moves back to their unique temp paths first
            // so cyclic renames never clobber live files, then restore every staged file to orig.
            for (_, c_tmp, c_dst) in completed.iter().rev() {
                let _ = std::fs::rename(c_dst, c_tmp);
            }
            for (r_orig, r_tmp, _) in staged.iter().rev() {
                if r_tmp.exists() {
                    let _ = std::fs::rename(r_tmp, r_orig);
                }
            }
            return Err(err).with_context(|| {
                format!("finalize rename {} -> {}", orig.display(), dst.display())
            });
        }
        completed.push((orig.clone(), tmp.clone(), dst.clone()));
    }

    // Build executed summary for photos (including paired photos if renamed)
    let mut executed = Vec::new();
    for item in plan {
        if item.changed {
            executed.push(ExecutedRename {
                photo_index: item.photo_index,
                old_path: item.original.clone(),
                new_path: item.target.clone(),
                linked_count: item.linked.len(),
            });
        }
    }
    Ok(executed)
}

pub fn default_rename_recipes() -> Vec<RenameRecipe> {
    vec![
        RenameRecipe {
            name: "Date + Event + Seq".to_string(),
            pattern: "{dateCaptured:YYYYMMDD}_{event}_{seq:3}".to_string(),
            start_seq: 1,
            find: String::new(),
            replace: String::new(),
            case_mode: RenameCase::Keep,
            include_linked_pairs: true,
        },
        RenameRecipe {
            name: "Date + City + Seq".to_string(),
            pattern: "{dateCaptured:YYYYMMDD}_{city}_{seq:3}".to_string(),
            start_seq: 1,
            find: String::new(),
            replace: String::new(),
            case_mode: RenameCase::Keep,
            include_linked_pairs: true,
        },
        RenameRecipe {
            name: "Date + Original Stem".to_string(),
            pattern: "{dateCaptured:YYYY-MM-DD}_{filenameNoExt}".to_string(),
            start_seq: 1,
            find: String::new(),
            replace: String::new(),
            case_mode: RenameCase::Keep,
            include_linked_pairs: true,
        },
        RenameRecipe {
            name: "Folder Sequence".to_string(),
            pattern: "{folder}_{seq:4}".to_string(),
            start_seq: 1,
            find: String::new(),
            replace: String::new(),
            case_mode: RenameCase::Lower,
            include_linked_pairs: true,
        },
    ]
}

pub fn load_rename_recipes() -> Vec<RenameRecipe> {
    let path = app_config_dir().join("rename_recipes.json");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Ok(list) = serde_json::from_str::<Vec<RenameRecipe>>(&text)
        && !list.is_empty()
    {
        return list;
    }
    default_rename_recipes()
}

pub fn save_rename_recipes(recipes: &[RenameRecipe]) {
    let dir = app_config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string_pretty(recipes) {
        let _ = std::fs::write(dir.join("rename_recipes.json"), json);
    }
}

pub fn path_file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entry(path: PathBuf, is_raw: bool) -> PhotoEntry {
        let file_name = path_file_name(&path);
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        PhotoEntry {
            path,
            file_name,
            extension,
            is_raw,
            file_size_bytes: 128,
            date_added_secs: 0,
        }
    }

    #[test]
    fn sanitize_and_case_transforms_work() {
        assert_eq!(sanitize_filename_stem("Oslo / Stortinget: 2026!"), "Oslo_Stortinget_2026!");
        assert_eq!(RenameCase::Title.apply("oslo_press-briefing"), "Oslo_Press-Briefing");
        assert_eq!(RenameCase::Lower.apply("IMG_001"), "img_001");
    }

    #[test]
    fn batch_rename_syncs_sidecars_and_raw_jpeg_pairs() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_rename_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let raw_path = tmp.join("DSC0001.CR3");
        let jpg_path = tmp.join("DSC0001.JPG");
        let xmp_path = tmp.join("DSC0001.xmp");
        std::fs::write(&raw_path, b"raw-data").unwrap();
        std::fs::write(&jpg_path, b"jpg-data").unwrap();
        std::fs::write(&xmp_path, b"<xmp/>").unwrap();

        let photos = vec![
            mk_entry(raw_path.clone(), true),
            mk_entry(jpg_path.clone(), false),
        ];

        let mut meta_map = HashMap::new();
        let mut meta = PhotoMetadata {
            date_created: Some("2026-06-19 14:30:00".to_string()),
            ..Default::default()
        };
        meta.location_created.city = "Oslo".to_string();
        meta_map.insert(raw_path.clone(), meta);

        let recipe = RenameRecipe {
            name: "Test".to_string(),
            pattern: "{dateCaptured:YYYYMMDD}_{city}_{seq:3}".to_string(),
            start_seq: 1,
            find: String::new(),
            replace: String::new(),
            case_mode: RenameCase::Keep,
            include_linked_pairs: true,
        };

        // Select ONLY the RAW file — the matching XMP and JPG pair should follow automatically!
        let plan = build_rename_plan(
            &photos,
            &[0],
            &meta_map,
            &HashMap::new(),
            &BTreeMap::new(),
            &recipe,
        );
        assert_eq!(plan.len(), 1);
        assert!(plan[0].changed);
        assert_eq!(path_file_name(&plan[0].target), "20260619_Oslo_001.CR3");
        assert_eq!(plan[0].linked.len(), 2);

        let executed = execute_rename_plan(&plan).unwrap();
        assert_eq!(executed.len(), 1);
        assert!(tmp.join("20260619_Oslo_001.CR3").exists());
        assert!(tmp.join("20260619_Oslo_001.JPG").exists());
        assert!(tmp.join("20260619_Oslo_001.xmp").exists());
        assert!(!raw_path.exists());
        assert!(!jpg_path.exists());
        assert!(!xmp_path.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn two_phase_rename_handles_cyclic_resequencing() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_rename_cycle_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let p1 = tmp.join("shot_001.jpg");
        let p2 = tmp.join("shot_002.jpg");
        std::fs::write(&p1, b"first").unwrap();
        std::fs::write(&p2, b"second").unwrap();

        let photos = vec![mk_entry(p1.clone(), false), mk_entry(p2.clone(), false)];
        let recipe = RenameRecipe {
            pattern: "shot_{seq:3}".to_string(),
            start_seq: 1,
            include_linked_pairs: false,
            ..Default::default()
        };

        // Reverse order: photo[1] -> shot_001.jpg, photo[0] -> shot_002.jpg
        let plan = build_rename_plan(
            &photos,
            &[1, 0],
            &HashMap::new(),
            &HashMap::new(),
            &BTreeMap::new(),
            &recipe,
        );
        execute_rename_plan(&plan).unwrap();

        assert_eq!(std::fs::read(&p1).unwrap(), b"second");
        assert_eq!(std::fs::read(&p2).unwrap(), b"first");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn batch_rename_avoids_sidecar_collisions_and_supports_case_only_rename() {
        let tmp = std::env::temp_dir().join(format!(
            "apa_rename_sc_collision_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        // Two unrelated photos (different extensions) with separate `.xmp` sidecars targeting the same stem
        let p1 = tmp.join("alpha.CR3");
        let x1 = tmp.join("alpha.xmp");
        let p2 = tmp.join("beta.JPG");
        let x2 = tmp.join("beta.xmp");
        std::fs::write(&p1, b"raw-alpha").unwrap();
        std::fs::write(&x1, b"<xmp>alpha</xmp>").unwrap();
        std::fs::write(&p2, b"jpg-beta").unwrap();
        std::fs::write(&x2, b"<xmp>beta</xmp>").unwrap();

        let photos = vec![mk_entry(p1.clone(), true), mk_entry(p2.clone(), false)];
        let recipe = RenameRecipe {
            pattern: "same_stem".to_string(),
            start_seq: 1,
            include_linked_pairs: false,
            ..Default::default()
        };
        let plan = build_rename_plan(
            &photos,
            &[0, 1],
            &HashMap::new(),
            &HashMap::new(),
            &BTreeMap::new(),
            &recipe,
        );
        execute_rename_plan(&plan).unwrap();

        // Both sidecars must survive intact without overwriting each other
        assert_eq!(std::fs::read(tmp.join("same_stem.xmp")).unwrap(), b"<xmp>alpha</xmp>");
        assert_eq!(std::fs::read(tmp.join("same_stem_2.xmp")).unwrap(), b"<xmp>beta</xmp>");

        // Case-only rename should not append `_2`
        let upper = tmp.join("IMG_CASE.JPG");
        std::fs::write(&upper, b"case-data").unwrap();
        let case_photos = vec![mk_entry(upper.clone(), false)];
        let case_recipe = RenameRecipe {
            pattern: String::new(),
            case_mode: RenameCase::Lower,
            include_linked_pairs: false,
            ..Default::default()
        };
        let case_plan = build_rename_plan(
            &case_photos,
            &[0],
            &HashMap::new(),
            &HashMap::new(),
            &BTreeMap::new(),
            &case_recipe,
        );
        assert_eq!(path_file_name(&case_plan[0].target), "img_case.JPG");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
