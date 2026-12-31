use crate::decoder::{PhotoEntry, is_raw_path};
use crate::edits::EditSettings;
use crate::metadata::{PhotoMetadata, TechnicalMeta, alt_sidecar_xmp_path, sidecar_xmp_path};
use crate::metadata_sidecar;
use crate::sidecar_ownership::VoiceMemoCompanions;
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
    /// `.photo_metadata/<filename>.meta.json` (SwiftUI's pending edits, history, provenance).
    /// Its `sourceFile` is updated to the new photo name.
    MetadataSidecar,
    /// The legacy stem-named `.photo_metadata/<stem>.meta.json`, shared by a RAW+JPEG pair but
    /// owned by one of them. Its `sourceFile` keeps pointing at that owner.
    LegacyMetadataSidecar,
    /// A stem `.xmp` shared with a same-stem photo that isn't renamed: copied, not moved.
    /// `strip_copy` / `strip_source` drop the RAW's develop block from the copy that ends up
    /// beside only non-RAW photos.
    SharedXmpSidecarCopy { strip_copy: bool, strip_source: bool },
    /// SwiftUI's linked voice memo, renamed to the photo's new stem (`voice-memo` artifact).
    VoiceMemo,
    /// SwiftUI's `.<filename>.voice-memo.json` relationship record (`voice-memo-relationship`).
    /// Its contents stay as they are: SwiftUI derives the memo name from the record's name.
    VoiceMemoRelationship,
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
    // SwiftUI's linked voice memos. A link that blocks the rename (missing or shared memo,
    // damaged record) is left out here and refused by `execute_rename_plan`.
    let mut memo_counts = crate::sidecar_ownership::VoiceMemoReferenceCounts::default();
    let mut voice_memos: HashMap<PathBuf, VoiceMemoCompanions> = HashMap::new();
    let stem_key = |p: &Path| {
        p.parent()
            .zip(p.file_stem().and_then(|s| s.to_str()))
            .map(|(dir, stem)| (dir.to_path_buf(), stem.to_ascii_lowercase()))
    };
    let selected_stems: HashSet<(PathBuf, String)> =
        selected_paths.iter().filter_map(|p| stem_key(p)).collect();
    for entry in photos.iter().filter(|e| {
        selected_paths.contains(&e.path)
            || stem_key(&e.path).is_some_and(|k| selected_stems.contains(&k))
    }) {
        if let Ok(Some(companions)) =
            crate::sidecar_ownership::voice_memo_rename_companions(&entry.path, &mut memo_counts)
        {
            if selected_paths.contains(&entry.path) {
                for sc in [&companions.record, &companions.memo] {
                    batch_source_sidecars_lower.insert(sc.to_string_lossy().to_ascii_lowercase());
                }
            }
            voice_memos.insert(entry.path.clone(), companions);
        }
    }
    for p in &selected_paths {
        for sc in [
            Some(sidecar_xmp_path(p)),
            Some(alt_sidecar_xmp_path(p)),
            Some(EditSettings::sidecar_path(p)),
            metadata_sidecar::sidecar_path(p),
            metadata_sidecar::legacy_sidecar_path(p),
        ]
        .into_iter()
        .flatten()
        {
            if sc.exists() {
                batch_source_sidecars_lower.insert(sc.to_string_lossy().to_ascii_lowercase());
            }
        }
    }
    let mut plan = Vec::with_capacity(selected_indices.len());

    // Pre-index sibling photos by (parent_dir, lowercase_stem) for fast RAW+JPEG pair lookup
    // (also used to find a pair partner that stays behind and keeps the shared `.xmp`)
    let mut siblings_by_stem: HashMap<(PathBuf, String), Vec<PathBuf>> = HashMap::new();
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

    // Photos and videos on disk by stem: a shared stem `.xmp` stays while one of them stays.
    let mut stem_siblings = crate::sidecar_ownership::StemSiblings::default();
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
        let meta_src = metadata_sidecar::sidecar_path(&entry.path);
        let will_move_meta = meta_src
            .as_ref()
            .is_some_and(|p| p.exists() && !claimed_linked_sources.contains(p));
        let legacy_meta_src = legacy_metadata_sidecar_for(&entry.path, &selected_paths, recipe);
        let will_move_legacy_meta = legacy_meta_src
            .as_ref()
            .is_some_and(|p| !claimed_linked_sources.contains(p));
        let voice_memo = voice_memos.get(&entry.path);
        let will_move_voice_memo = voice_memo.is_some();
        let no_path = PathBuf::new();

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
                (
                    will_move_meta,
                    meta_src.as_ref().unwrap_or(&no_path),
                    metadata_sidecar::sidecar_path(&cand).unwrap_or_default(),
                ),
                (
                    will_move_legacy_meta,
                    legacy_meta_src.as_ref().unwrap_or(&no_path),
                    metadata_sidecar::legacy_sidecar_path(&cand).unwrap_or_default(),
                ),
                (
                    will_move_voice_memo,
                    voice_memo.map(|v| &v.record).unwrap_or(&no_path),
                    voice_memo.and_then(|v| v.targets(&cand)).map(|t| t.0).unwrap_or_default(),
                ),
                (
                    will_move_voice_memo,
                    voice_memo.map(|v| &v.memo).unwrap_or(&no_path),
                    voice_memo.and_then(|v| v.targets(&cand)).map(|t| t.1).unwrap_or_default(),
                ),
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
            // 1. Standard `.xmp` sidecar. One shared with a same-stem photo that stays behind
            // is copied, so that photo keeps it (SwiftUI's `preservesSource`).
            if will_move_xmp && claimed_linked_sources.insert(xmp_src.clone()) {
                let xmp_dst = sidecar_xmp_path(&target);
                if xmp_dst != xmp_src {
                    let stem_key = entry
                        .path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| (parent.to_path_buf(), s.to_ascii_lowercase()));
                    let entry_is_raw = is_raw_path(&entry.path);
                    let listed = stem_key.and_then(|k| siblings_by_stem.get(&k));
                    // A linked RAW+JPEG partner from the photo list moves along.
                    let moves_along = |sib: &PathBuf| {
                        recipe.include_linked_pairs
                            && is_raw_path(sib) != entry_is_raw
                            && listed.is_some_and(|l| l.contains(sib))
                    };
                    let staying: Vec<PathBuf> = stem_siblings
                        .of(&entry.path)
                        .unwrap_or_else(|| listed.cloned().unwrap_or_default())
                        .into_iter()
                        .filter(|sib| {
                            *sib != entry.path && !selected_paths.contains(sib) && !moves_along(sib)
                        })
                        .collect();
                    let kind = if staying.is_empty() {
                        LinkedFileKind::XmpSidecar
                    } else {
                        // The RAW owns the Camera Raw block: whichever copy ends up beside
                        // only non-RAW photos loses it, or that JPEG would adopt the RAW's
                        // develop settings in place of its own.
                        let raw_stays = staying.iter().any(|p| is_raw_path(p));
                        let pair_has_raw = entry_is_raw || raw_stays;
                        LinkedFileKind::SharedXmpSidecarCopy {
                            strip_copy: pair_has_raw && !entry_is_raw,
                            strip_source: pair_has_raw && !raw_stays,
                        }
                    };
                    linked.push(LinkedFileRename {
                        original: xmp_src,
                        target: xmp_dst,
                        kind,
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

            // 4. `.photo_metadata` sidecars, as SwiftUI's rename artifact registry does
            if will_move_meta
                && let (Some(src), Some(dst)) =
                    (meta_src.clone(), metadata_sidecar::sidecar_path(&target))
                && dst != src
                && claimed_linked_sources.insert(src.clone())
            {
                linked.push(LinkedFileRename {
                    original: src,
                    target: dst,
                    kind: LinkedFileKind::MetadataSidecar,
                });
            }
            if will_move_legacy_meta
                && let (Some(src), Some(dst)) = (
                    legacy_meta_src.clone(),
                    metadata_sidecar::legacy_sidecar_path(&target),
                )
                && dst != src
                && claimed_linked_sources.insert(src.clone())
            {
                linked.push(LinkedFileRename {
                    original: src,
                    target: dst,
                    kind: LinkedFileKind::LegacyMetadataSidecar,
                });
            }

            // 4b. SwiftUI's linked voice memo and its relationship record
            if let Some(companions) = voice_memo {
                push_voice_memo_companions(companions, &target, &mut linked, &mut claimed_linked_sources);
            }

            // 5. Linked RAW+JPEG pair (if unselected sibling shares exact same stem)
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
                        // Also move the paired photo's own `.ext.xmp`, `.edits.json` and
                        // `.photo_metadata/<filename>.meta.json` sidecars
                        let mut sib_sidecars = vec![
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
                        ];
                        if let (Some(src), Some(dst)) = (
                            metadata_sidecar::sidecar_path(sib),
                            metadata_sidecar::sidecar_path(&sib_dst),
                        ) {
                            sib_sidecars.push((src, dst, LinkedFileKind::MetadataSidecar));
                        }
                        if let Some(v) = voice_memos.get(sib)
                            && let Some((record_dst, memo_dst)) = v.targets(&sib_dst)
                        {
                            sib_sidecars.push((v.record.clone(), record_dst, LinkedFileKind::VoiceMemoRelationship));
                            sib_sidecars.push((v.memo.clone(), memo_dst, LinkedFileKind::VoiceMemo));
                        }
                        for (sc_src, sc_dst, sc_kind) in sib_sidecars {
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

/// Adds the memo and relationship record that follow a photo renamed to `target`.
fn push_voice_memo_companions(
    companions: &VoiceMemoCompanions,
    target: &Path,
    linked: &mut Vec<LinkedFileRename>,
    claimed_linked_sources: &mut HashSet<PathBuf>,
) {
    let Some((record_dst, memo_dst)) = companions.targets(target) else {
        return;
    };
    for (src, dst, kind) in [
        (&companions.record, record_dst, LinkedFileKind::VoiceMemoRelationship),
        (&companions.memo, memo_dst, LinkedFileKind::VoiceMemo),
    ] {
        if dst != *src && claimed_linked_sources.insert(src.clone()) {
            linked.push(LinkedFileRename { original: src.clone(), target: dst, kind });
        }
    }
}

/// SwiftUI only renames photos whose voice memo links are usable: a damaged record, a missing
/// memo, or a memo linked to more than one photo stops the whole batch before anything moves.
fn check_voice_memo_links(plan: &[RenamePlanItem]) -> Result<()> {
    let mut counts = crate::sidecar_ownership::VoiceMemoReferenceCounts::default();
    for item in plan.iter().filter(|i| i.changed) {
        let partners = item
            .linked
            .iter()
            .filter(|l| l.kind == LinkedFileKind::PairedPhoto)
            .map(|l| &l.original);
        for photo in std::iter::once(&item.original).chain(partners) {
            crate::sidecar_ownership::voice_memo_rename_companions(photo, &mut counts)
                .map_err(|message| anyhow!(message))?;
        }
    }
    Ok(())
}

/// The legacy `.photo_metadata/<stem>.meta.json` that should move with `photo`: one it owns
/// (`sourceFile`), one without a known owner, or one its RAW+JPEG partner owns when that
/// partner moves along as a linked pair. A selected owner carries it on its own entry.
fn legacy_metadata_sidecar_for(
    photo: &Path,
    selected: &HashSet<PathBuf>,
    recipe: &RenameRecipe,
) -> Option<PathBuf> {
    let legacy = metadata_sidecar::legacy_sidecar_path(photo)?;
    if Some(&legacy) == metadata_sidecar::sidecar_path(photo).as_ref() || !legacy.exists() {
        return None;
    }
    let Some(owner) =
        crate::sidecar_ownership::record_owner(&legacy).filter(|o| !o.is_empty())
    else {
        return Some(legacy);
    };
    let key = crate::reservation_lock::normalize_key_component;
    if key(&owner) == key(photo.file_name()?.to_str()?) {
        return Some(legacy);
    }
    let owner_path = photo.with_file_name(&owner);
    if !owner_path.exists() {
        return Some(legacy);
    }
    let owner_key = key(&owner_path.to_string_lossy());
    if selected.iter().any(|p| key(&p.to_string_lossy()) == owner_key) {
        return None;
    }
    (recipe.include_linked_pairs && is_raw_path(&owner_path) != is_raw_path(photo))
        .then_some(legacy)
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
        // A `.photo_metadata/` sidecar is covered by its photo folder's reservation.
        .map(|p| match p.file_name().and_then(|n| n.to_str()) {
            Some(metadata_sidecar::DIRECTORY_NAME) => p.parent().unwrap_or(p),
            _ => p,
        })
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

/// One file move. `source_file` is the `sourceFile` a `.meta.json` gets at its new name. A
/// `copy` leaves the source in place; `strip_copy` / `strip_source` drop the develop block.
struct RenameOp {
    src: PathBuf,
    dst: PathBuf,
    source_file: Option<String>,
    copy: bool,
    strip_copy: bool,
    strip_source: bool,
}

/// Execute a batch rename plan using a two-phase temporary rename strategy with rollback,
/// preventing cyclic swaps or partial renames from clobbering files.
pub fn execute_rename_plan(plan: &[RenamePlanItem]) -> Result<Vec<ExecutedRename>> {
    // Flatten all file moves (main photos + linked sidecars/pairs)
    let mut moves: Vec<(PathBuf, PathBuf, Option<(LinkedFileKind, &RenamePlanItem)>)> = Vec::new();
    for item in plan {
        if !item.changed {
            continue;
        }
        moves.push((item.original.clone(), item.target.clone(), None));
        for l in &item.linked {
            if l.original != l.target && l.original.exists() {
                moves.push((l.original.clone(), l.target.clone(), Some((l.kind, item))));
            }
        }
    }

    if moves.is_empty() {
        return Ok(Vec::new());
    }
    check_voice_memo_links(plan)?;

    // SwiftUI's BatchRename holds the `folder:` reservation exclusively while it moves files,
    // so neither app (nor the MCP helper) writes a sidecar into a half-renamed folder.
    let folder_pairs: Vec<(PathBuf, PathBuf)> =
        moves.iter().map(|(src, dst, _)| (src.clone(), dst.clone())).collect();
    let _folder_leases = reserve_rename_folders(&folder_pairs)?;

    // `.meta.json` owners are read under the lock, before anything moves.
    let renamed_photos = renamed_photo_names(plan);
    let mut ops = Vec::with_capacity(moves.len());
    for (src, dst, link) in moves {
        let source_file = match link {
            Some((kind @ (LinkedFileKind::MetadataSidecar | LinkedFileKind::LegacyMetadataSidecar), item)) => {
                metadata_sidecar_source_file(&src, &dst, kind, item, &renamed_photos)?
            }
            _ => None,
        };
        let (copy, strip_copy, strip_source) = match link {
            Some((LinkedFileKind::SharedXmpSidecarCopy { strip_copy, strip_source }, _)) => {
                (true, strip_copy, strip_source)
            }
            _ => (false, false, false),
        };
        ops.push(RenameOp { src, dst, source_file, copy, strip_copy, strip_source });
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Phase 1: move every source to a unique temporary path in the same directory
    let mut staged: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::with_capacity(ops.len()); // (orig, temp, final)
    for (i, op) in ops.iter().enumerate() {
        let src = &op.src;
        let parent = src
            .parent()
            .ok_or_else(|| anyhow!("missing parent directory for {}", src.display()))?;
        let fname = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        let tmp = parent.join(format!(".apa_rename_{stamp}_{i}_{fname}"));

        let result = if op.copy {
            std::fs::copy(src, &tmp).map(|_| ())
        } else {
            std::fs::rename(src, &tmp)
        };
        if let Err(err) = result {
            // Roll back all phase-1 moves
            for ((orig, staged_tmp, _), op) in staged.iter().zip(&ops).rev() {
                unstage(op, staged_tmp, orig);
            }
            return Err(err).with_context(|| format!("stage rename {}", src.display()));
        }
        staged.push((src.clone(), tmp, op.dst.clone()));
    }

    // Metadata changes only after every source is staged; the original bytes are kept so a
    // rollback restores them before files return to their names (SwiftUI's order).
    let mut rewritten: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let restore_and_unstage = |rewritten: &[(PathBuf, Vec<u8>)]| {
        for (tmp, original) in rewritten.iter().rev() {
            let _ = write_file_atomically(tmp, original);
        }
        for ((r_orig, r_tmp, _), op) in staged.iter().zip(&ops).rev() {
            if r_tmp.exists() {
                unstage(op, r_tmp, r_orig);
            }
        }
    };
    for (op, (_, tmp, _)) in ops.iter().zip(&staged) {
        let result = if let Some(source_file) = &op.source_file {
            rewrite_source_file(tmp, source_file)
        } else if op.strip_copy {
            strip_develop_block(tmp)
        } else {
            continue;
        };
        match result {
            Ok(Some(original)) => rewritten.push((tmp.clone(), original)),
            Ok(None) => {}
            Err(err) => {
                restore_and_unstage(&rewritten);
                return Err(err).with_context(|| format!("update {}", op.src.display()));
            }
        }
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
            restore_and_unstage(&rewritten);
            return Err(err).with_context(|| {
                format!("finalize rename {} -> {}", orig.display(), dst.display())
            });
        }
        completed.push((orig.clone(), tmp.clone(), dst.clone()));
    }

    // A RAW renamed away from its JPEG left the shared `.xmp` beside only the JPEG: strip the
    // RAW's develop block there too (the renamed copy carries it). Best effort: the rename
    // itself succeeded.
    for op in ops.iter().filter(|op| op.strip_source) {
        if let Err(err) = strip_develop_block(&op.src) {
            eprintln!(
                "Rename: couldn't remove the RAW's edits from {}: {err:#}",
                op.src.display()
            );
        }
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

/// Undoes one phase-1 step: a staged copy is deleted, a staged move goes back.
fn unstage(op: &RenameOp, tmp: &Path, orig: &Path) {
    if op.copy {
        let _ = std::fs::remove_file(tmp);
    } else {
        let _ = std::fs::rename(tmp, orig);
    }
}

/// Removes the develop block from the XMP sidecar at `path`. Returns the original bytes when
/// the file changed.
fn strip_develop_block(path: &Path) -> Result<Option<Vec<u8>>> {
    let original = std::fs::read(path)?;
    let Some(stripped) = std::str::from_utf8(&original)
        .ok()
        .and_then(crate::metadata::xmp::xmp_without_develop)
    else {
        return Ok(None);
    };
    write_file_atomically(path, stripped.as_bytes())?;
    Ok(Some(original))
}

/// Old photo path (normalized key) → new file name, for every photo the plan renames.
fn renamed_photo_names(plan: &[RenamePlanItem]) -> HashMap<String, String> {
    let key = |p: &Path| crate::reservation_lock::normalize_key_component(&p.to_string_lossy());
    let mut names = HashMap::new();
    for item in plan.iter().filter(|i| i.changed) {
        let photos = std::iter::once((&item.original, &item.target)).chain(
            item.linked
                .iter()
                .filter(|l| l.kind == LinkedFileKind::PairedPhoto)
                .map(|l| (&l.original, &l.target)),
        );
        for (original, target) in photos {
            names.insert(key(original), path_file_name(target));
        }
    }
    names
}

/// The `sourceFile` a moved `.meta.json` should name, or `None` to move it unchanged (it has
/// none, like those older Rust builds wrote). A file that isn't a JSON object stops the rename
/// before anything moves, as in SwiftUI.
fn metadata_sidecar_source_file(
    src: &Path,
    dst: &Path,
    kind: LinkedFileKind,
    item: &RenamePlanItem,
    renamed_photos: &HashMap<String, String>,
) -> Result<Option<String>> {
    let bytes = std::fs::read(src).with_context(|| format!("read {}", src.display()))?;
    let Ok(serde_json::Value::Object(object)) = serde_json::from_slice(&bytes) else {
        return Err(anyhow!(
            "The saved metadata file {} couldn't be read.",
            src.display()
        ));
    };
    let Some(owner) = object.get("sourceFile").and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    if kind == LinkedFileKind::MetadataSidecar {
        let name = path_file_name(dst);
        return Ok(name.strip_suffix(".meta.json").map(str::to_string));
    }
    // A stem-named legacy record keeps pointing at its actual owner when that owner moves.
    let folder = item.original.parent().unwrap_or(Path::new(""));
    let owner_key =
        crate::reservation_lock::normalize_key_component(&folder.join(owner).to_string_lossy());
    Ok(Some(
        renamed_photos
            .get(&owner_key)
            .cloned()
            .unwrap_or_else(|| path_file_name(&item.target)),
    ))
}

/// Sets `sourceFile` in the `.meta.json` at `path`, written the way SwiftUI writes sidecars.
/// Returns the original bytes when the file changed.
fn rewrite_source_file(path: &Path, source_file: &str) -> Result<Option<Vec<u8>>> {
    let original = std::fs::read(path)?;
    let mut value: serde_json::Value = serde_json::from_slice(&original)?;
    let Some(object) = value.as_object_mut() else {
        return Err(anyhow!("not a JSON object"));
    };
    if object.get("sourceFile").and_then(|v| v.as_str()) == Some(source_file) {
        return Ok(None);
    }
    object.insert("sourceFile".into(), serde_json::Value::String(source_file.to_string()));
    write_file_atomically(path, &metadata_sidecar::to_swift_json(&value))?;
    Ok(Some(original))
}

fn write_file_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!("{name}.apa_write"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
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
    /// SwiftUI's rename registry carries `.photo_metadata/<filename>.meta.json` and the legacy
    /// `<stem>.meta.json` along, updating `sourceFile` (the legacy record keeps naming its owner).
    #[test]
    fn rename_carries_photo_metadata_sidecars_and_updates_source_file() {
        let tmp = crate::test_support::TempDir::new("rename_meta_json");
        let dir = tmp.path();
        let raw = dir.join("DSC0002.NEF");
        let jpg = dir.join("DSC0002.JPG");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&jpg, b"jpg").unwrap();
        let meta_dir = dir.join(".photo_metadata");
        std::fs::create_dir_all(&meta_dir).unwrap();
        let sidecar = |owner: &str, extra: &str| {
            format!(
                "{{\n  \"pendingChanges\" : true,\n  \"schemaVersion\" : 1,\n  \"sourceFile\" : \"{owner}\"{extra},\n  \"version\" : 1\n}}"
            )
        };
        std::fs::write(meta_dir.join("DSC0002.NEF.meta.json"), sidecar("DSC0002.NEF", "")).unwrap();
        std::fs::write(
            meta_dir.join("DSC0002.JPG.meta.json"),
            sidecar("DSC0002.JPG", ",\n  \"futureKey\" : [1, 2]"),
        )
        .unwrap();
        // The legacy stem record belongs to the JPEG.
        std::fs::write(meta_dir.join("DSC0002.meta.json"), sidecar("DSC0002.JPG", "")).unwrap();

        let photos = vec![mk_entry(raw.clone(), true), mk_entry(jpg.clone(), false)];
        let recipe = RenameRecipe {
            pattern: "Match_{seq:2}".to_string(),
            include_linked_pairs: true,
            ..Default::default()
        };
        // Only the RAW is selected; the JPEG follows as its linked pair.
        let plan = build_rename_plan(
            &photos,
            &[0],
            &HashMap::new(),
            &HashMap::new(),
            &BTreeMap::new(),
            &recipe,
        );
        let kinds: Vec<_> = plan[0].linked.iter().map(|l| l.kind).collect();
        assert!(kinds.contains(&LinkedFileKind::MetadataSidecar));
        assert!(kinds.contains(&LinkedFileKind::LegacyMetadataSidecar));
        execute_rename_plan(&plan).unwrap();

        let read = |name: &str| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(meta_dir.join(name)).unwrap()).unwrap()
        };
        assert!(dir.join("Match_01.NEF").exists() && dir.join("Match_01.JPG").exists());
        assert_eq!(read("Match_01.NEF.meta.json")["sourceFile"], "Match_01.NEF");
        let jpeg_sidecar = read("Match_01.JPG.meta.json");
        assert_eq!(jpeg_sidecar["sourceFile"], "Match_01.JPG");
        assert_eq!(jpeg_sidecar["futureKey"], serde_json::json!([1, 2]));
        assert_eq!(jpeg_sidecar["pendingChanges"], true);
        assert_eq!(read("Match_01.meta.json")["sourceFile"], "Match_01.JPG");
        let leftovers: Vec<_> = std::fs::read_dir(&meta_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("DSC0002") || n.contains("apa_"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    /// A legacy stem record owned by a partner that stays behind stays with it.
    #[test]
    fn legacy_metadata_sidecar_stays_with_an_owner_that_is_not_renamed() {
        let tmp = crate::test_support::TempDir::new("rename_meta_owner");
        let dir = tmp.path();
        let raw = dir.join("DSC0003.NEF");
        let jpg = dir.join("DSC0003.JPG");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&jpg, b"jpg").unwrap();
        let meta_dir = dir.join(".photo_metadata");
        std::fs::create_dir_all(&meta_dir).unwrap();
        let legacy = meta_dir.join("DSC0003.meta.json");
        std::fs::write(&legacy, br#"{"sourceFile":"DSC0003.JPG"}"#).unwrap();

        let photos = vec![mk_entry(raw.clone(), true), mk_entry(jpg.clone(), false)];
        let recipe = RenameRecipe {
            pattern: "Solo".to_string(),
            include_linked_pairs: false,
            ..Default::default()
        };
        let plan = build_rename_plan(
            &photos,
            &[0],
            &HashMap::new(),
            &HashMap::new(),
            &BTreeMap::new(),
            &recipe,
        );
        assert!(plan[0].linked.is_empty());
        execute_rename_plan(&plan).unwrap();
        assert!(dir.join("Solo.NEF").exists());
        assert!(legacy.exists());
    }

    /// An unreadable `.meta.json` stops the rename before anything moves.
    #[test]
    fn unreadable_metadata_sidecar_stops_the_rename_untouched() {
        let tmp = crate::test_support::TempDir::new("rename_meta_bad");
        let dir = tmp.path();
        let jpg = dir.join("IMG_1.JPG");
        std::fs::write(&jpg, b"jpg").unwrap();
        let meta_dir = dir.join(".photo_metadata");
        std::fs::create_dir_all(&meta_dir).unwrap();
        std::fs::write(meta_dir.join("IMG_1.JPG.meta.json"), b"not json").unwrap();
        let photos = vec![mk_entry(jpg.clone(), false)];
        let recipe = RenameRecipe {
            pattern: "Renamed".to_string(),
            ..Default::default()
        };
        let plan = build_rename_plan(
            &photos,
            &[0],
            &HashMap::new(),
            &HashMap::new(),
            &BTreeMap::new(),
            &recipe,
        );
        assert!(execute_rename_plan(&plan).is_err());
        assert!(jpg.exists());
        assert!(meta_dir.join("IMG_1.JPG.meta.json").exists());
    }
    fn voice_memo_link(image: &str, memo: &str) -> String {
        format!(
            r#"{{"schemaVersion":2,"profileIdentifier":"sony-dual-card-exact-capture-v1","imageFilename":"{image}","memoFilename":"{memo}"}}"#
        )
    }

    /// SwiftUI's rename artifacts: the memo takes the new stem and the relationship record the
    /// new filename; the record's contents are left alone.
    #[test]
    fn rename_carries_the_swiftui_voice_memo_and_its_link() {
        let tmp = crate::test_support::TempDir::new("rename_voice_memo");
        let dir = tmp.path();
        let jpg = dir.join("DSC1.JPG");
        std::fs::write(&jpg, b"jpg").unwrap();
        std::fs::write(dir.join("DSC1.WAV"), b"RIFF memo").unwrap();
        let link = voice_memo_link("DSC1.JPG", "DSC1.WAV");
        std::fs::write(dir.join(".DSC1.JPG.voice-memo.json"), &link).unwrap();
        // Something already named like the memo target pushes the batch to a free name.
        std::fs::write(dir.join("Goal.WAV"), b"unrelated").unwrap();

        let photos = vec![mk_entry(jpg.clone(), false)];
        let recipe = RenameRecipe { pattern: "Goal".to_string(), ..Default::default() };
        let plan = build_rename_plan(&photos, &[0], &HashMap::new(), &HashMap::new(), &BTreeMap::new(), &recipe);
        assert_eq!(plan[0].target, dir.join("Goal_2.JPG"));
        let kinds: Vec<_> = plan[0].linked.iter().map(|l| (l.kind, l.target.clone())).collect();
        assert!(kinds.contains(&(LinkedFileKind::VoiceMemo, dir.join("Goal_2.WAV"))));
        assert!(kinds.contains(&(LinkedFileKind::VoiceMemoRelationship, dir.join(".Goal_2.JPG.voice-memo.json"))));

        execute_rename_plan(&plan).unwrap();
        assert_eq!(std::fs::read(dir.join("Goal_2.WAV")).unwrap(), b"RIFF memo");
        assert_eq!(std::fs::read_to_string(dir.join(".Goal_2.JPG.voice-memo.json")).unwrap(), link);
        assert_eq!(std::fs::read(dir.join("Goal.WAV")).unwrap(), b"unrelated");
        assert!(!dir.join("DSC1.WAV").exists() && !dir.join(".DSC1.JPG.voice-memo.json").exists());
        let (_, memo) = crate::sidecar_ownership::voice_memo_link(&dir.join("Goal_2.JPG")).unwrap().unwrap();
        assert_eq!(memo, dir.join("Goal_2.WAV"));
    }

    /// A missing or shared memo stops the batch before anything moves, with SwiftUI's message.
    #[test]
    fn unusable_voice_memo_links_stop_the_rename_untouched() {
        let tmp = crate::test_support::TempDir::new("rename_voice_memo_blocked");
        let dir = tmp.path();
        let jpg = dir.join("DSC1.JPG");
        let arw = dir.join("DSC1.ARW");
        std::fs::write(&jpg, b"jpg").unwrap();
        std::fs::write(&arw, b"raw").unwrap();
        std::fs::write(dir.join(".DSC1.JPG.voice-memo.json"), voice_memo_link("DSC1.JPG", "DSC1.WAV")).unwrap();
        let photos = vec![mk_entry(jpg.clone(), false), mk_entry(arw.clone(), true)];
        let recipe = RenameRecipe { pattern: "Goal".to_string(), ..Default::default() };
        let plan = |selected: &[usize]| {
            build_rename_plan(&photos, selected, &HashMap::new(), &HashMap::new(), &BTreeMap::new(), &recipe)
        };

        let err = execute_rename_plan(&plan(&[0])).unwrap_err().to_string();
        assert!(err.starts_with("The saved voice memo DSC1.WAV is missing."), "{err}");
        assert!(jpg.exists() && arw.exists());

        std::fs::write(dir.join("DSC1.WAV"), b"RIFF").unwrap();
        std::fs::write(dir.join(".DSC1.ARW.voice-memo.json"), voice_memo_link("DSC1.ARW", "DSC1.WAV")).unwrap();
        // Selecting only the RAW still moves the JPEG partner, whose link shares the memo.
        let err = execute_rename_plan(&plan(&[1])).unwrap_err().to_string();
        assert!(err.contains("linked to more than one photo"), "{err}");
        assert!(jpg.exists() && arw.exists() && dir.join("DSC1.WAV").exists());
    }

    /// A RAW+JPEG pair split by a rename keeps the shared `.xmp` on both sides; the copy beside
    /// only the JPEG loses the RAW's develop block (SwiftUI's split-pair handling).
    #[test]
    fn splitting_a_raw_jpeg_pair_copies_the_shared_xmp_and_keeps_develop_with_the_raw() {
        const PAIR_XMP: &str =
            include_str!("../tests/fixtures/swift_compat/raw_jpeg_pair_stem.xmp");
        let has_develop = |path: &Path| {
            let xml = std::fs::read_to_string(path).unwrap();
            (xml.contains("Exposure2012"), xml.contains("Synthetic pair headline"))
        };
        for rename_raw in [false, true] {
            let tmp = crate::test_support::TempDir::new("rename_split_pair");
            let dir = tmp.path();
            let raw = dir.join("DSC0004.NEF");
            let jpg = dir.join("DSC0004.JPG");
            let xmp = dir.join("DSC0004.xmp");
            std::fs::write(&raw, b"raw").unwrap();
            std::fs::write(&jpg, b"jpg").unwrap();
            std::fs::write(&xmp, PAIR_XMP).unwrap();
            let photos = vec![mk_entry(raw.clone(), true), mk_entry(jpg.clone(), false)];
            let recipe = RenameRecipe {
                pattern: "Split".to_string(),
                include_linked_pairs: false,
                ..Default::default()
            };
            let selected = if rename_raw { 0 } else { 1 };
            let plan = build_rename_plan(
                &photos,
                &[selected],
                &HashMap::new(),
                &HashMap::new(),
                &BTreeMap::new(),
                &recipe,
            );
            execute_rename_plan(&plan).unwrap();

            let copy = dir.join("Split.xmp");
            // Both sides keep their descriptive record; develop stays wherever the RAW is.
            assert_eq!(has_develop(&copy), (rename_raw, true), "renamed RAW: {rename_raw}");
            assert_eq!(has_develop(&xmp), (!rename_raw, true), "renamed RAW: {rename_raw}");
            if !rename_raw {
                assert_eq!(std::fs::read_to_string(&xmp).unwrap(), PAIR_XMP);
            }
        }
    }
}
