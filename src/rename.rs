use crate::decoder::{PhotoEntry, is_raw_path};
use crate::edits::EditSettings;
use crate::metadata::{PhotoMetadata, TechnicalMeta, alt_sidecar_xmp_path, sidecar_xmp_path};
use crate::metadata_sidecar;
use crate::rename_recipe_store::CollisionChoice;
use crate::sidecar_ownership::VoiceMemoCompanions;
use crate::swift_rename_recipe::{
    BatchRenameRecipe, Disposition, Evaluation, MetadataField, MissingValuePolicy, Problem,
    RenameContext, Token, deleting_path_extension, evaluate, path_extension,
};
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Case mode of a legacy Rust rename recipe (`rename_recipes.json`, imported once into
/// SwiftUI's recipe library by `rename_recipe_store`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RenameCase {
    #[default]
    Keep,
    Lower,
    Upper,
    Title,
}

/// A legacy Rust pattern recipe (`{dateCaptured:YYYYMMDD}_{event}_{seq:3}`), read only to
/// migrate it.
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
            name: String::new(),
            pattern: String::new(),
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
    pub status: RenameItemStatus,
    /// The recipe's filename before conflict handling (`None` when it produced none).
    pub requested: Option<String>,
    pub issues: Vec<RenameIssue>,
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

/// How a selected photo fares in a rename plan (SwiftUI's `RenamePlanEntryDisposition`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameItemStatus {
    Rename,
    Unchanged,
    Skipped,
    Blocked,
}

/// What a rename issue is about (SwiftUI's `RenamePlanIssue.Kind`). Callers count and classify
/// issues by kind; `text` is the translated sentence shown to people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameIssueKind {
    MissingValue,
    RecipeProblem,
    InvalidFilename,
    DuplicateTarget,
    ExistingDestination,
    UnrecognizedImageExtension,
    CaseOnlyRename,
    DeterministicSuffixApplied,
    DeterministicSuffixExhausted,
}

impl RenameIssueKind {
    /// SwiftUI's raw kind name, used in preflight issue codes.
    pub fn code(self) -> &'static str {
        match self {
            Self::MissingValue => "missingValue",
            Self::RecipeProblem => "recipeProblem",
            Self::InvalidFilename => "invalidFilename",
            Self::DuplicateTarget => "duplicateTarget",
            Self::ExistingDestination => "existingDestination",
            Self::UnrecognizedImageExtension => "unrecognizedImageExtension",
            Self::CaseOnlyRename => "caseOnlyRename",
            Self::DeterministicSuffixApplied => "deterministicSuffixApplied",
            Self::DeterministicSuffixExhausted => "deterministicSuffixExhausted",
        }
    }

    /// Counted under "conflicts" in the rename summary (`BatchRenameIssueSummary.conflictCount`).
    pub fn is_conflict(self) -> bool {
        matches!(
            self,
            Self::DuplicateTarget
                | Self::ExistingDestination
                | Self::DeterministicSuffixApplied
                | Self::DeterministicSuffixExhausted
        )
    }

    /// Counted under "invalid" in the rename summary (`invalidFilenameCount`).
    pub fn is_invalid(self) -> bool {
        matches!(self, Self::InvalidFilename | Self::RecipeProblem)
    }
}

/// A preview note for one row. Blocking issues stop the whole rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameIssue {
    pub blocking: bool,
    pub kind: RenameIssueKind,
    pub text: String,
}

impl RenameIssue {
    fn blocking(kind: RenameIssueKind, text: impl Into<String>) -> Self {
        Self {
            blocking: true,
            kind,
            text: text.into(),
        }
    }

    fn warning(kind: RenameIssueKind, text: impl Into<String>) -> Self {
        Self {
            blocking: false,
            kind,
            text: text.into(),
        }
    }
}

/// The recipe and options a rename plan is built from.
#[derive(Debug, Clone, Copy)]
pub struct RenameSettings<'a> {
    pub recipe: &'a BatchRenameRecipe,
    pub collision: CollisionChoice,
    /// Rust's "Sync Pairs": an unselected RAW/JPEG partner with the same stem moves along.
    pub include_linked_pairs: bool,
}

/// SwiftUI's `RenamePlan.canExecute` plus "at least one file changes".
pub fn plan_can_execute(plan: &[RenamePlanItem]) -> bool {
    plan.iter().any(|item| item.changed)
        && !plan.iter().flat_map(|item| &item.issues).any(|issue| issue.blocking)
}

/// The per-file values SwiftUI's browser passes to the recipe (`BrowserViewModel.renameSelected`).
pub fn rename_context(
    path: &Path,
    meta: &PhotoMetadata,
    tech: &TechnicalMeta,
    sequence_index: i64,
) -> RenameContext {
    let file_times = std::fs::metadata(path).ok();
    let to_utc = |t: std::io::Result<SystemTime>| t.ok().map(chrono::DateTime::<chrono::Utc>::from);
    let mut metadata = HashMap::new();
    let mut put = |field: MetadataField, value: &str| {
        metadata.insert(field, value.to_string());
    };
    put(MetadataField::Title, &meta.headline);
    if !meta.creators.is_empty() {
        put(MetadataField::Creator, &meta.creators.join(", "));
    }
    put(MetadataField::CreatorJobTitle, &meta.creator_job_title);
    put(MetadataField::JobId, &meta.job_id);
    put(MetadataField::Event, &meta.event);
    put(MetadataField::City, &meta.location_created.city);
    put(MetadataField::Country, &meta.location_created.country);
    put(MetadataField::CountryCode, &meta.location_created.country_code);
    put(MetadataField::Rating, &meta.rating.min(5).to_string());
    put(MetadataField::ColorLabel, meta.color_label.display_name());
    RenameContext {
        original_filename: path_file_name(path),
        sequence_index,
        capture_date: tech.captured.as_deref().and_then(parse_capture_date),
        file_creation_date: file_times.as_ref().and_then(|m| to_utc(m.created())),
        file_modification_date: file_times.as_ref().and_then(|m| to_utc(m.modified())),
        metadata,
        job_title: None,
        import_title: None,
    }
}

/// SwiftUI's `renameDate(from:)`: ISO 8601 with a zone, or `yyyy:MM:dd HH:mm:ss`,
/// `yyyy-MM-dd HH:mm:ss`, `yyyy-MM-dd` in the local time zone. The EXIF offset this app appends
/// to the capture time is not part of SwiftUI's capture date, so it is ignored.
fn parse_capture_date(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
    let text = text.trim();
    if text.as_bytes().get(10) == Some(&b'T') {
        // `ISO8601DateFormatter` needs a zone designator.
        let zoned = text.ends_with('Z') || text.get(19..).is_some_and(|t| t.contains(['+', '-']));
        return zoned.then(|| crate::swift_codable::parse_iso8601(text)).flatten();
    }
    let local = |naive: NaiveDateTime| {
        Local
            .from_local_datetime(&naive)
            .earliest()
            .map(|t| t.with_timezone(&chrono::Utc))
    };
    if let Some(head) = text.get(..19)
        && let Ok(naive) = NaiveDateTime::parse_from_str(head, "%Y-%m-%d %H:%M:%S")
            .or_else(|_| NaiveDateTime::parse_from_str(head, "%Y:%m:%d %H:%M:%S"))
    {
        return local(naive);
    }
    if text.len() == 10
        && let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d")
    {
        return local(date.and_hms_opt(0, 0, 0)?);
    }
    None
}

/// SwiftUI's `pairedSequenceIndexes`: zero-based, and same-folder same-stem photos share one.
fn paired_sequence_indexes(paths: &[&Path]) -> Vec<i64> {
    let mut assigned: HashMap<String, i64> = HashMap::new();
    paths
        .iter()
        .map(|path| {
            let key = path.with_extension("").to_string_lossy().to_lowercase();
            let next = assigned.len() as i64;
            *assigned.entry(key).or_insert(next)
        })
        .collect()
}

/// `invalidFilenameReason`, worded as SwiftUI's preview shows it.
fn invalid_filename_reason(name: &str) -> Option<&'static str> {
    if crate::swift_text::trim_whitespace(name).is_empty() {
        return Some(tr!("Filename is empty"));
    }
    if name == "." || name == ".." {
        return Some(tr!("Filename cannot be . or .."));
    }
    if name.chars().any(|c| {
        matches!(c, '/' | '\\' | ':' | '?' | '%' | '*' | '|' | '"' | '<' | '>')
            || crate::swift_text::is_control_character(c)
    }) {
        return Some(tr!("Filename contains a forbidden character"));
    }
    if name.ends_with('.') || name.chars().last().is_some_and(char::is_whitespace) {
        return Some(tr!("Filename ends in a space or period"));
    }
    if name.len() > 255 {
        return Some(tr!("Filename is too long"));
    }
    None
}

/// `appendingSuffix(to:separator:number:)`: `name 2.jpg`.
fn appending_suffix(filename: &str, number: usize) -> String {
    let stem = deleting_path_extension(filename);
    let ext = path_extension(filename);
    if ext.is_empty() {
        format!("{stem} {number}")
    } else {
        format!("{stem} {number}.{ext}")
    }
}

fn missing_value_issues(evaluation: &Evaluation, recipe: &BatchRenameRecipe) -> Vec<RenameIssue> {
    let (resolution, blocking) = match &recipe.missing_value_policy {
        MissingValuePolicy::Empty => (tr!("empty"), false),
        MissingValuePolicy::Fallback(_) => (tr!("fallback"), false),
        MissingValuePolicy::PreserveOriginal => (tr!("preserve original"), false),
        MissingValuePolicy::Skip => (tr!("skip"), false),
        MissingValuePolicy::Block => (tr!("blocked"), true),
    };
    evaluation
        .missing_values
        .iter()
        .map(|missing| {
            let token = match &missing.token {
                Token::OriginalFilename => tr!("original filename").to_string(),
                Token::OriginalStem => tr!("original name").to_string(),
                Token::OriginalExtension => tr!("extension").to_string(),
                Token::Sequence(_) => tr!("sequence").to_string(),
                Token::Date(_) => tr!("date").to_string(),
                Token::Metadata(field) => field.raw().to_string(),
                Token::JobTitle => tr!("job title").to_string(),
                Token::ImportTitle => tr!("import title").to_string(),
            };
            RenameIssue {
                blocking,
                kind: RenameIssueKind::MissingValue,
                text: tr!("Missing %@ (%@)", token, resolution),
            }
        })
        .collect()
}

/// Number of suffix attempts for "Append number" (`appendDeterministicSuffix`).
const SUFFIX_ATTEMPTS: usize = 10_000;

/// Builds the preview plan for renaming `selected_indices` (in visible order) with a SwiftUI
/// recipe: every row gets a status, its issues, and the linked sidecars and pair files that move.
pub fn build_rename_plan(
    photos: &[PhotoEntry],
    selected_indices: &[usize],
    metadata_map: &HashMap<PathBuf, PhotoMetadata>,
    technical_map: &HashMap<PathBuf, TechnicalMeta>,
    settings: &RenameSettings<'_>,
) -> Vec<RenamePlanItem> {
    let recipe = settings.recipe;
    let selected: Vec<(usize, &PhotoEntry)> = selected_indices
        .iter()
        .filter_map(|&idx| photos.get(idx).map(|e| (idx, e)))
        .collect();
    let selected_paths: HashSet<PathBuf> = selected.iter().map(|(_, e)| e.path.clone()).collect();
    let sequence_indexes =
        paired_sequence_indexes(&selected.iter().map(|(_, e)| e.path.as_path()).collect::<Vec<_>>());
    let evaluations: Vec<Evaluation> = selected
        .iter()
        .zip(&sequence_indexes)
        .map(|((_, entry), &seq)| {
            let meta = metadata_map.get(&entry.path).cloned().unwrap_or_default();
            let tech = technical_map.get(&entry.path).cloned().unwrap_or_default();
            evaluate(recipe, &rename_context(&entry.path, &meta, &tech, seq))
        })
        .collect();

    // Photos whose recipe result moves them: their current paths (and sidecars) can be reused.
    let vacating_paths: HashSet<PathBuf> = selected
        .iter()
        .zip(&evaluations)
        .filter(|((_, entry), eval)| {
            eval.disposition == Disposition::Rename
                && eval.proposed_filename.as_deref().is_some_and(|name| {
                    invalid_filename_reason(name).is_none()
                        && entry.path.parent().map(|p| p.join(name)).as_ref() != Some(&entry.path)
                })
        })
        .map(|((_, entry), _)| entry.path.clone())
        .collect();
    let selected_paths_lower: HashSet<String> = vacating_paths
        .iter()
        .map(|p| p.to_string_lossy().to_ascii_lowercase())
        .collect();

    // Track claimed target paths (case-insensitively for macOS/Windows safety) and the row that
    // claimed them, including sidecar targets so distinct sidecars never overwrite each other.
    let mut claimed: HashMap<String, usize> = HashMap::new();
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
            if vacating_paths.contains(&entry.path) {
                for sc in [&companions.record, &companions.memo] {
                    batch_source_sidecars_lower.insert(sc.to_string_lossy().to_ascii_lowercase());
                }
            }
            voice_memos.insert(entry.path.clone(), companions);
        }
    }
    for p in &vacating_paths {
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
    let mut plan = Vec::with_capacity(selected.len());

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

    for (row, ((idx, entry), evaluation)) in selected.iter().zip(&evaluations).enumerate() {
        let idx = *idx;
        let Some(parent) = entry.path.parent() else {
            continue;
        };
        let mut issues = missing_value_issues(evaluation, recipe);
        issues.extend(evaluation.problems.iter().map(|problem| match problem {
            Problem::InvalidRegularExpression { pattern, .. } => {
                RenameIssue::blocking(
                    RenameIssueKind::RecipeProblem,
                    tr!("Invalid regular expression: %@", pattern),
                )
            }
        }));
        let not_moving = |status: RenameItemStatus,
                          requested: Option<String>,
                          issues: Vec<RenameIssue>| RenamePlanItem {
            photo_index: idx,
            original: entry.path.clone(),
            target: entry.path.clone(),
            linked: Vec::new(),
            changed: false,
            status,
            requested,
            issues,
        };
        match evaluation.disposition {
            Disposition::Block => {
                plan.push(not_moving(RenameItemStatus::Blocked, None, issues));
                continue;
            }
            Disposition::Skip => {
                plan.push(not_moving(RenameItemStatus::Skipped, None, issues));
                continue;
            }
            Disposition::Rename | Disposition::PreserveOriginal => {}
        }
        let Some(requested) = evaluation.proposed_filename.clone() else {
            issues.push(RenameIssue::blocking(
                RenameIssueKind::InvalidFilename,
                tr!("Filename is empty"),
            ));
            plan.push(not_moving(RenameItemStatus::Blocked, None, issues));
            continue;
        };
        if let Some(reason) = invalid_filename_reason(&requested) {
            issues.push(RenameIssue::blocking(RenameIssueKind::InvalidFilename, reason));
            plan.push(not_moving(RenameItemStatus::Blocked, Some(requested), issues));
            continue;
        }
        if crate::decoder::is_supported_photo(&entry.path)
            && !crate::decoder::is_supported_photo(Path::new(&requested))
        {
            issues.push(RenameIssue::warning(
                RenameIssueKind::UnrecognizedImageExtension,
                tr!("No recognized image extension. This file will disappear from image views, including Compare. Keep a dot followed by an image extension, such as .jpg."),
            ));
        }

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
        let legacy_meta_src = legacy_metadata_sidecar_for(
            &entry.path,
            &selected_paths,
            settings.include_linked_pairs,
        );
        let will_move_legacy_meta = legacy_meta_src
            .as_ref()
            .is_some_and(|p| !claimed_linked_sources.contains(p));
        let voice_memo = voice_memos.get(&entry.path);
        let will_move_voice_memo = voice_memo.is_some();
        let no_path = PathBuf::new();

        // The first conflict for a candidate filename: a row claimed it, or a file outside the
        // batch (or one of the sidecars it would need) already exists.
        let conflict_for = |name: &str,
                            claimed: &HashMap<String, usize>|
         -> Option<(RenameIssueKind, String)> {
            let cand = parent.join(name);
            let key = cand.to_string_lossy().to_ascii_lowercase();
            if let Some(other) = claimed.get(&key) {
                return Some((
                        RenameIssueKind::DuplicateTarget,
                        tr!("Duplicates row %lld", other + 1),
                    ));
            }
            if cand.exists() && cand != entry.path && !selected_paths_lower.contains(&key) {
                return Some((
                    RenameIssueKind::ExistingDestination,
                    tr!("Already exists: %@", name),
                ));
            }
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
                if let Some(other) = claimed.get(&sc_key) {
                    return Some((
                        RenameIssueKind::DuplicateTarget,
                        tr!("Duplicates row %lld", other + 1),
                    ));
                }
                if sc_dst.exists()
                    && sc_dst != *sc_src
                    && !batch_source_sidecars_lower.contains(&sc_key)
                {
                    return Some((
                        RenameIssueKind::ExistingDestination,
                        tr!("Already exists: %@", path_file_name(sc_dst)),
                    ));
                }
            }
            None
        };
        // Sidecar keys a free candidate claims along with the photo.
        let sidecar_claims = |name: &str| -> Vec<String> {
            let cand = parent.join(name);
            [
                (will_move_xmp, sidecar_xmp_path(&cand)),
                (will_move_alt_xmp, alt_sidecar_xmp_path(&cand)),
                (will_move_ed, EditSettings::sidecar_path(&cand)),
                (will_move_meta, metadata_sidecar::sidecar_path(&cand).unwrap_or_default()),
                (
                    will_move_legacy_meta,
                    metadata_sidecar::legacy_sidecar_path(&cand).unwrap_or_default(),
                ),
                (
                    will_move_voice_memo,
                    voice_memo.and_then(|v| v.targets(&cand)).map(|t| t.0).unwrap_or_default(),
                ),
                (
                    will_move_voice_memo,
                    voice_memo.and_then(|v| v.targets(&cand)).map(|t| t.1).unwrap_or_default(),
                ),
            ]
            .into_iter()
            .filter(|(will_move, _)| *will_move)
            .map(|(_, dst)| dst.to_string_lossy().to_ascii_lowercase())
            .collect()
        };

        // Preserve-original promises not to alter the photo, so it never gets a suffix.
        let policy = if evaluation.disposition == Disposition::PreserveOriginal {
            CollisionChoice::Block
        } else {
            settings.collision
        };
        let resolved_name = match conflict_for(&requested, &claimed) {
            None => Some(requested.clone()),
            Some(conflict) => match policy {
                CollisionChoice::Block => {
                    issues.push(RenameIssue::blocking(conflict.0, conflict.1));
                    plan.push(not_moving(RenameItemStatus::Blocked, Some(requested), issues));
                    continue;
                }
                CollisionChoice::Skip => {
                    issues.push(RenameIssue::warning(conflict.0, conflict.1));
                    plan.push(not_moving(RenameItemStatus::Skipped, Some(requested), issues));
                    continue;
                }
                CollisionChoice::DeterministicSuffix => {
                    issues.push(RenameIssue::warning(conflict.0, conflict.1));
                    (2..2 + SUFFIX_ATTEMPTS)
                        .map(|n| appending_suffix(&requested, n))
                        .find(|name| {
                            invalid_filename_reason(name).is_none()
                                && conflict_for(name, &claimed).is_none()
                        })
                }
            },
        };
        let Some(name) = resolved_name else {
            issues.push(RenameIssue::blocking(
                RenameIssueKind::DeterministicSuffixExhausted,
                tr!("Could not find a free suffix in %lld attempts", SUFFIX_ATTEMPTS),
            ));
            plan.push(not_moving(RenameItemStatus::Blocked, Some(requested), issues));
            continue;
        };
        if name != requested {
            issues.push(RenameIssue::warning(
                RenameIssueKind::DeterministicSuffixApplied,
                tr!("Conflict resolved: %@ → %@", requested, name),
            ));
        }
        let target = parent.join(&name);
        claimed.insert(target.to_string_lossy().to_ascii_lowercase(), row);
        for key in sidecar_claims(&name) {
            claimed.insert(key, row);
        }
        if target != entry.path
            && target.to_string_lossy().to_lowercase() == entry.path.to_string_lossy().to_lowercase()
        {
            issues.push(RenameIssue::warning(
                RenameIssueKind::CaseOnlyRename,
                tr!("Case-only rename"),
            ));
        }
        let candidate_stem = deleting_path_extension(&name).to_string();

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
                        settings.include_linked_pairs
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
            if settings.include_linked_pairs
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
                    if sib_dst != *sib && !sib_exists_outside && !claimed.contains_key(&sib_key) {
                        claimed.insert(sib_key, row);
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
                                && !claimed.contains_key(&sc_key)
                                && claimed_linked_sources.insert(sc_src.clone())
                            {
                                claimed.insert(sc_key, row);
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
            status: if changed {
                RenameItemStatus::Rename
            } else {
                RenameItemStatus::Unchanged
            },
            requested: Some(requested),
            issues,
        });
    }

    enforce_staying_sources(&mut plan);
    plan
}

/// A photo that ends up not moving (blocked, skipped, unchanged) keeps its path and sidecars,
/// so any rename into them is blocked too, repeatedly (SwiftUI's accepted-source dependencies).
fn enforce_staying_sources(plan: &mut [RenamePlanItem]) {
    loop {
        let mut occupied: HashSet<String> = HashSet::new();
        for item in plan.iter().filter(|item| !item.changed) {
            let p = &item.original;
            occupied.insert(p.to_string_lossy().to_ascii_lowercase());
            let memo = crate::sidecar_ownership::voice_memo_link(p).ok().flatten();
            for sc in [
                Some(alt_sidecar_xmp_path(p)),
                Some(EditSettings::sidecar_path(p)),
                metadata_sidecar::sidecar_path(p),
                crate::sidecar_ownership::voice_memo_record_path(p),
                memo.map(|(_, memo)| memo),
            ]
            .into_iter()
            .flatten()
            {
                if sc.exists() {
                    occupied.insert(sc.to_string_lossy().to_ascii_lowercase());
                }
            }
        }
        let mut blocked_any = false;
        for item in plan.iter_mut().filter(|item| item.changed) {
            let hit = std::iter::once(&item.target)
                .chain(item.linked.iter().map(|l| &l.target))
                .find(|t| occupied.contains(&t.to_string_lossy().to_ascii_lowercase()))
                .cloned();
            if let Some(hit) = hit {
                item.issues.push(RenameIssue::blocking(
                    RenameIssueKind::ExistingDestination,
                    tr!("Already exists: %@", path_file_name(&hit)),
                ));
                item.status = RenameItemStatus::Blocked;
                item.changed = false;
                item.target = item.original.clone();
                item.linked.clear();
                blocked_any = true;
            }
        }
        if !blocked_any {
            return;
        }
    }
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
    include_linked_pairs: bool,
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
    (include_linked_pairs && is_raw_path(&owner_path) != is_raw_path(photo))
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

    use crate::swift_rename_recipe::{Component, DateSource, DateTokenSpec, SequenceSpec, CaptureFallback};

    /// `<components>.<Extension>` with empty missing values.
    fn recipe(mut components: Vec<Component>) -> BatchRenameRecipe {
        components.push(Component::Literal(".".into()));
        components.push(Component::Token(Token::OriginalExtension));
        let mut recipe = BatchRenameRecipe::new("Test", components);
        recipe.missing_value_policy = MissingValuePolicy::Empty;
        recipe
    }

    fn lit(text: &str) -> Component {
        Component::Literal(text.into())
    }

    fn seq(start: i64, padding: i64) -> Component {
        Component::Token(Token::Sequence(SequenceSpec { start, step: 1, padding }))
    }

    fn plan_with(
        photos: &[PhotoEntry],
        selected: &[usize],
        recipe: &BatchRenameRecipe,
        collision: CollisionChoice,
        include_linked_pairs: bool,
    ) -> Vec<RenamePlanItem> {
        build_rename_plan(
            photos,
            selected,
            &HashMap::new(),
            &HashMap::new(),
            &RenameSettings { recipe, collision, include_linked_pairs },
        )
    }

    #[test]
    fn sanitize_works() {
        assert_eq!(sanitize_filename_stem("Oslo / Stortinget: 2026!"), "Oslo_Stortinget_2026!");
    }

    #[test]
    fn capture_dates_parse_like_swiftui() {
        use chrono::{Local, TimeZone};
        let local = |y, m, d, h, mi, sec| Local.with_ymd_and_hms(y, m, d, h, mi, sec).unwrap().with_timezone(&chrono::Utc);
        assert_eq!(parse_capture_date("2026-06-19 14:30:00"), Some(local(2026, 6, 19, 14, 30, 0)));
        assert_eq!(parse_capture_date("2026:06:19 14:30:00"), Some(local(2026, 6, 19, 14, 30, 0)));
        assert_eq!(parse_capture_date("2026-06-19 14:30:00+02:00"), Some(local(2026, 6, 19, 14, 30, 0)));
        assert_eq!(parse_capture_date("2026-06-19"), Some(local(2026, 6, 19, 0, 0, 0)));
        assert_eq!(
            parse_capture_date("2026-06-19T14:30:00Z"),
            chrono::DateTime::from_timestamp(1_781_879_400, 0)
        );
        assert_eq!(parse_capture_date("2026-06-19T14:30:00"), None);
        assert_eq!(parse_capture_date("June"), None);
    }

    #[test]
    fn pairs_share_sequence_numbers_and_conflicts_follow_the_choice() {
        let tmp = crate::test_support::TempDir::new("rename_conflicts");
        let dir = tmp.path();
        for name in ["a.CR3", "a.JPG", "b.JPG", "taken.JPG"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let photos: Vec<_> = ["a.CR3", "a.JPG", "b.JPG", "taken.JPG"]
            .iter()
            .map(|n| mk_entry(dir.join(n), n.ends_with("CR3")))
            .collect();
        let numbered = recipe(vec![lit("shot-"), seq(1, 2)]);
        let plan = plan_with(&photos, &[0, 1, 2], &numbered, CollisionChoice::Block, false);
        let names: Vec<_> = plan.iter().map(|p| path_file_name(&p.target)).collect();
        assert_eq!(names, ["shot-01.CR3", "shot-01.JPG", "shot-02.JPG"]);
        assert!(plan_can_execute(&plan));

        let fixed = recipe(vec![lit("taken")]);
        let blocked = plan_with(&photos, &[2], &fixed, CollisionChoice::Block, false);
        assert_eq!(blocked[0].status, RenameItemStatus::Blocked);
        assert_eq!(blocked[0].issues[0].text, "Already exists: taken.JPG");
        assert!(!plan_can_execute(&blocked));

        let skipped = plan_with(&photos, &[2], &fixed, CollisionChoice::Skip, false);
        assert_eq!(skipped[0].status, RenameItemStatus::Skipped);
        assert!(!skipped[0].issues[0].blocking);

        let suffixed = plan_with(&photos, &[2], &fixed, CollisionChoice::DeterministicSuffix, false);
        assert_eq!(path_file_name(&suffixed[0].target), "taken 2.JPG");
        assert_eq!(suffixed[0].requested.as_deref(), Some("taken.JPG"));
        assert!(suffixed[0].issues.iter().any(|i| i.text == "Conflict resolved: taken.JPG → taken 2.JPG"));

        // Two rows asking for one name.
        let same = plan_with(&photos, &[1, 2], &fixed, CollisionChoice::DeterministicSuffix, false);
        let names: Vec<_> = same.iter().map(|p| path_file_name(&p.target)).collect();
        assert_eq!(names, ["taken 2.JPG", "taken 3.JPG"]);
        let dup = plan_with(&photos, &[1, 2], &recipe(vec![lit("new")]), CollisionChoice::Block, false);
        assert_eq!(dup[1].issues[0].text, "Duplicates row 1");

        // A photo that stays keeps its name: renaming onto it is blocked.
        let mut onto_b = recipe(vec![lit("b")]);
        onto_b.missing_value_policy = MissingValuePolicy::Block;
        let swap = plan_with(&photos, &[1], &onto_b, CollisionChoice::Block, false);
        assert_eq!(swap[0].status, RenameItemStatus::Blocked);

        // Missing values follow the recipe policy; invalid names block.
        let mut missing = recipe(vec![Component::Token(Token::Metadata(MetadataField::City))]);
        missing.missing_value_policy = MissingValuePolicy::Block;
        let plan = plan_with(&photos, &[2], &missing, CollisionChoice::Block, false);
        assert_eq!(plan[0].issues[0].text, "Missing city (blocked)");
        let mut slash = recipe(vec![lit("a/b")]);
        slash.sanitization.enabled = false;
        let plan = plan_with(&photos, &[2], &slash, CollisionChoice::Block, false);
        assert_eq!(plan[0].issues[0].text, "Filename contains a forbidden character");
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
        let mut meta = PhotoMetadata::default();
        meta.location_created.city = "Oslo".to_string();
        meta_map.insert(raw_path.clone(), meta);
        let mut tech_map = HashMap::new();
        tech_map.insert(
            raw_path.clone(),
            TechnicalMeta {
                captured: Some("2026-06-19 12:30:00".to_string()),
                ..Default::default()
            },
        );

        let recipe = recipe(vec![
            Component::Token(Token::Date(DateTokenSpec {
                source: DateSource::Capture(CaptureFallback::None),
                format: "yyyyMMdd".into(),
            })),
            lit("_"),
            Component::Token(Token::Metadata(MetadataField::City)),
            lit("_"),
            seq(1, 3),
        ]);

        // Select ONLY the RAW file — the matching XMP and JPG pair should follow automatically!
        let plan = build_rename_plan(
            &photos,
            &[0],
            &meta_map,
            &tech_map,
            &RenameSettings {
                recipe: &recipe,
                collision: CollisionChoice::Block,
                include_linked_pairs: true,
            },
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
        let recipe = recipe(vec![lit("shot_"), seq(1, 3)]);

        // Reverse order: photo[1] -> shot_001.jpg, photo[0] -> shot_002.jpg
        let plan = plan_with(&photos, &[1, 0], &recipe, CollisionChoice::Block, false);
        assert!(plan_can_execute(&plan), "{plan:?}");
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
        let recipe = recipe(vec![lit("same_stem")]);
        let plan = plan_with(&photos, &[0, 1], &recipe, CollisionChoice::DeterministicSuffix, false);
        execute_rename_plan(&plan).unwrap();

        // Both sidecars must survive intact without overwriting each other
        assert_eq!(std::fs::read(tmp.join("same_stem.xmp")).unwrap(), b"<xmp>alpha</xmp>");
        assert_eq!(std::fs::read(tmp.join("same_stem 2.xmp")).unwrap(), b"<xmp>beta</xmp>");
        assert!(tmp.join("same_stem 2.JPG").exists());

        // Case-only rename should not get a suffix
        let upper = tmp.join("IMG_CASE.JPG");
        std::fs::write(&upper, b"case-data").unwrap();
        let case_photos = vec![mk_entry(upper.clone(), false)];
        let mut case_recipe = BatchRenameRecipe::new("Case", vec![Component::Token(Token::OriginalFilename)]);
        case_recipe.case_conversion = crate::swift_rename_recipe::CaseConversion::Lowercase;
        let case_plan = plan_with(&case_photos, &[0], &case_recipe, CollisionChoice::Block, false);
        assert_eq!(path_file_name(&case_plan[0].target), "img_case.jpg");
        assert!(case_plan[0].issues.iter().any(|i| i.text == "Case-only rename"));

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
        let recipe = recipe(vec![lit("Match_"), seq(1, 2)]);
        // Only the RAW is selected; the JPEG follows as its linked pair.
        let plan = plan_with(&photos, &[0], &recipe, CollisionChoice::Block, true);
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
        let recipe = recipe(vec![lit("Solo")]);
        let plan = plan_with(&photos, &[0], &recipe, CollisionChoice::Block, false);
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
        let recipe = recipe(vec![lit("Renamed")]);
        let plan = plan_with(&photos, &[0], &recipe, CollisionChoice::Block, true);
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
        let recipe = recipe(vec![lit("Goal")]);
        let plan = plan_with(&photos, &[0], &recipe, CollisionChoice::DeterministicSuffix, true);
        assert_eq!(plan[0].target, dir.join("Goal 2.JPG"));
        let kinds: Vec<_> = plan[0].linked.iter().map(|l| (l.kind, l.target.clone())).collect();
        assert!(kinds.contains(&(LinkedFileKind::VoiceMemo, dir.join("Goal 2.WAV"))));
        assert!(kinds.contains(&(LinkedFileKind::VoiceMemoRelationship, dir.join(".Goal 2.JPG.voice-memo.json"))));

        execute_rename_plan(&plan).unwrap();
        assert_eq!(std::fs::read(dir.join("Goal 2.WAV")).unwrap(), b"RIFF memo");
        assert_eq!(std::fs::read_to_string(dir.join(".Goal 2.JPG.voice-memo.json")).unwrap(), link);
        assert_eq!(std::fs::read(dir.join("Goal.WAV")).unwrap(), b"unrelated");
        assert!(!dir.join("DSC1.WAV").exists() && !dir.join(".DSC1.JPG.voice-memo.json").exists());
        let (_, memo) = crate::sidecar_ownership::voice_memo_link(&dir.join("Goal 2.JPG")).unwrap().unwrap();
        assert_eq!(memo, dir.join("Goal 2.WAV"));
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
        let recipe = recipe(vec![lit("Goal")]);
        let plan = |selected: &[usize]| {
            plan_with(&photos, selected, &recipe, CollisionChoice::DeterministicSuffix, true)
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
            let recipe = recipe(vec![lit("Split")]);
            let selected = if rename_raw { 0 } else { 1 };
            let plan = plan_with(&photos, &[selected], &recipe, CollisionChoice::Block, false);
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
