//! Slack-style inline `@person` and `#keyword` mention detection, candidate ranking,
//! and persisted prefix-pick memory for Description & Extended Description editing.
//!
//! Mirrors SwiftUI PRs #163, #164, and #165 (`InlineMentionService` & `InlineMentionMemoryStore`),
//! plus the shortcut codes, slot badges and macro rows of 3d72cbcf, 66d21f4b and e6e0d308.

use crate::caption_names::CaptionNameListStyle;
use crate::structured_import::{canonical_keyword_key, search_fold_key};
use crate::templates::app_config_dir;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineMentionTriggerKind {
    Person,
    Keyword,
}

impl InlineMentionTriggerKind {
    pub fn raw_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Keyword => "keyword",
        }
    }
}

/// Active single-word `@query` or `#query` immediately before the cursor.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InlineMentionQuery {
    pub kind: InlineMentionTriggerKind,
    /// UTF-8 byte range `[start..end)` covering the trigger char (`@` or `#`) through the cursor.
    pub start_byte: usize,
    pub end_byte: usize,
    /// Text typed after the trigger character (never contains whitespace).
    pub query: String,
}

/// Candidate fed into `rank_inline_mentions` from photo/mission/structured/approved/folder sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineMentionCandidate {
    pub kind: InlineMentionTriggerKind,
    pub canonical_value: String,
    pub title: Option<String>,
    pub synonyms: Vec<String>,
    /// Optional ancestor breadcrumb in the structured tree (e.g. `"sport › fotball"`).
    pub context_path: Option<String>,
    /// Exact structured expansion values for this node's tree path (used on Enter).
    pub expansion_values: Option<Vec<String>>,
    pub related_keywords: Vec<String>,
    pub category_keywords: Vec<String>,
    /// Explicit `@` shortcut codes, trimmed and lowercased (`"1"` for Folder Priority slot 1,
    /// `"f1"` for confirmed face #1, `"vg7"` / `"h7"` for jersey #7, `"lr"` / `"all"` for everyone).
    pub shortcut_codes: Vec<String>,
    /// Compact badge shown on the mention row (`"1"`, `"F1"`, `"1 · vg7"`, `"L→R"`, `"All"`).
    pub slot_badge: Option<String>,
    /// When set, this is a *macro* row: Enter tags all of these names in Person Shown instead of
    /// treating `canonical_value` as one person (`@lr`, `@all`).
    pub metadata_person_names: Option<Vec<String>>,
    /// Only surfaces when a non-empty query matches one of its `shortcut_codes`.
    pub is_code_triggered_only: bool,
    /// Also listed for an empty query, although typed text only matches its codes (the
    /// "everyone in the photo" row).
    pub is_listed_without_query: bool,
    /// Lower values rank higher when match quality and memory scores tie.
    pub source_priority: usize,
    pub source_label: String,
    pub original_order: usize,
}

impl InlineMentionCandidate {
    pub fn person(
        name: impl Into<String>,
        title: Option<String>,
        source_priority: usize,
        source_label: impl Into<String>,
        original_order: usize,
    ) -> Self {
        Self {
            kind: InlineMentionTriggerKind::Person,
            canonical_value: name.into(),
            title: title.and_then(|t| {
                let tr = t.trim();
                (!tr.is_empty()).then(|| tr.to_string())
            }),
            synonyms: Vec::new(),
            context_path: None,
            expansion_values: None,
            related_keywords: Vec::new(),
            category_keywords: Vec::new(),
            shortcut_codes: Vec::new(),
            slot_badge: None,
            metadata_person_names: None,
            is_code_triggered_only: false,
            is_listed_without_query: false,
            source_priority,
            source_label: source_label.into(),
            original_order,
        }
    }

    pub fn keyword(
        name: impl Into<String>,
        source_priority: usize,
        source_label: impl Into<String>,
        original_order: usize,
    ) -> Self {
        Self {
            kind: InlineMentionTriggerKind::Keyword,
            canonical_value: name.into(),
            title: None,
            synonyms: Vec::new(),
            context_path: None,
            expansion_values: None,
            related_keywords: Vec::new(),
            category_keywords: Vec::new(),
            shortcut_codes: Vec::new(),
            slot_badge: None,
            metadata_person_names: None,
            is_code_triggered_only: false,
            is_listed_without_query: false,
            source_priority,
            source_label: source_label.into(),
            original_order,
        }
    }

    /// Sets the `@` shortcut codes (trimmed, lowercased, empties dropped) and the row badge.
    pub fn with_codes<S: AsRef<str>>(mut self, codes: &[S], slot_badge: Option<String>) -> Self {
        self.shortcut_codes = normalized_shortcut_codes(codes);
        self.slot_badge = slot_badge
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());
        self
    }

    /// Turns the row into a code-only macro that tags all `names` on Enter (`@lr`, `@all`).
    pub fn as_macro(mut self, names: Vec<String>, listed_without_query: bool) -> Self {
        self.metadata_person_names = Some(names);
        self.is_code_triggered_only = true;
        self.is_listed_without_query = listed_without_query;
        self
    }
}

fn normalized_shortcut_codes<S: AsRef<str>>(codes: &[S]) -> Vec<String> {
    codes
        .iter()
        .map(|c| c.as_ref().trim().to_lowercase())
        .filter(|c| !c.is_empty())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineMentionConfirmAction {
    /// Space: replace inline with `Name ` / `keyword `; do NOT mutate Person Shown / Keywords.
    Space,
    /// Return / Click: deliberate confirm — replace inline (`title Name` for titled people,
    /// `keyword` for keywords) AND add to Person Shown / Keywords.
    Enter,
    /// Tab: for people, insert title only (falling back to name if untitled); for keywords,
    /// insert keyword without trailing space; do NOT mutate metadata.
    Tab,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineMentionMatch {
    pub id: String,
    pub kind: InlineMentionTriggerKind,
    pub canonical_value: String,
    pub title: Option<String>,
    pub context_path: Option<String>,
    pub expansion_values: Option<Vec<String>>,
    pub related_keywords: Vec<String>,
    pub category_keywords: Vec<String>,
    pub slot_badge: Option<String>,
    pub shortcut_codes: Vec<String>,
    pub metadata_person_names: Option<Vec<String>>,
    pub source_label: String,
    pub matched_by_title: bool,
    /// Matched through a shortcut code (`@1`, `@f2`, `@all`); such picks are not remembered.
    pub matched_by_code: bool,
}

impl InlineMentionMatch {
    /// Stable key for prefix-pick memory matching Swift `InlineMentionMatch.memoryKey` (PR #164):
    /// homonymous structured keywords in different tree branches (and top-level structured keywords)
    /// are learned independently, while people deduplicate by canonical name across sources.
    pub fn memory_key(&self) -> String {
        let base = canonical_keyword_key(&self.canonical_value);
        if self.kind == InlineMentionTriggerKind::Keyword {
            if let Some(ref ctx) = self.context_path
                && !ctx.trim().is_empty()
            {
                return format!("{base}|{}", canonical_keyword_key(ctx));
            }
            if self.expansion_values.is_some() {
                return format!("{base}|<root>");
            }
        }
        base
    }

    pub fn insertion_text(&self, action: InlineMentionConfirmAction) -> String {
        match (self.kind, action) {
            (InlineMentionTriggerKind::Person, InlineMentionConfirmAction::Space) => {
                format!("{} ", self.canonical_value)
            }
            (InlineMentionTriggerKind::Person, InlineMentionConfirmAction::Enter) => {
                if self.is_macro() {
                    return self.canonical_value.clone();
                }
                if let Some(ref title) = self.title
                    && !title.is_empty()
                {
                    format!("{title} {}", self.canonical_value)
                } else {
                    self.canonical_value.clone()
                }
            }
            (InlineMentionTriggerKind::Person, InlineMentionConfirmAction::Tab) => {
                if self.is_macro() {
                    return self.canonical_value.clone();
                }
                if let Some(ref title) = self.title
                    && !title.is_empty()
                {
                    title.clone()
                } else {
                    self.canonical_value.clone()
                }
            }
            (InlineMentionTriggerKind::Keyword, InlineMentionConfirmAction::Space) => {
                format!("{} ", self.canonical_value)
            }
            (
                InlineMentionTriggerKind::Keyword,
                InlineMentionConfirmAction::Enter | InlineMentionConfirmAction::Tab,
            ) => self.canonical_value.clone(),
        }
    }

    pub fn adds_to_metadata(&self, action: InlineMentionConfirmAction) -> bool {
        action == InlineMentionConfirmAction::Enter
    }

    /// A row that stands for several people (`@lr`, `@all`).
    pub fn is_macro(&self) -> bool {
        self.metadata_person_names.is_some()
    }

    /// Prefix picks are remembered only for typed text that matched a name, never a code
    /// (MP:1506).
    pub fn records_memory_for_query(&self, query: &str) -> bool {
        !query.is_empty() && !self.matched_by_code
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineMentionMemoryScore {
    pub count: u32,
    pub last_used_unix: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MemoryEntry {
    kind: InlineMentionTriggerKind,
    prefix: String,
    normalized_value: String,
    count: u32,
    last_used_unix: i64,
}

/// SwiftUI's `InlineMentionMemoryStore.Entry`, JSON-encoded as `Data` under the
/// `inlineMentionMemory` defaults key. `lastUsed` is a `Date` in Foundation's default
/// encoding: seconds since 2001-01-01.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SwiftMemoryEntry {
    kind: InlineMentionTriggerKind,
    prefix: String,
    normalized_value: String,
    count: i64,
    last_used: f64,
}

/// Seconds between the Unix epoch and Foundation's reference date (2001-01-01).
const FOUNDATION_REFERENCE_DATE_UNIX: i64 = 978_307_200;

impl From<&MemoryEntry> for SwiftMemoryEntry {
    fn from(e: &MemoryEntry) -> Self {
        Self {
            kind: e.kind,
            prefix: e.prefix.clone(),
            normalized_value: e.normalized_value.clone(),
            count: i64::from(e.count),
            last_used: (e.last_used_unix - FOUNDATION_REFERENCE_DATE_UNIX) as f64,
        }
    }
}

impl From<SwiftMemoryEntry> for MemoryEntry {
    fn from(e: SwiftMemoryEntry) -> Self {
        Self {
            kind: e.kind,
            prefix: e.prefix,
            normalized_value: e.normalized_value,
            count: e.count.clamp(0, i64::from(u32::MAX)) as u32,
            last_used_unix: e.last_used.floor() as i64 + FOUNDATION_REFERENCE_DATE_UNIX,
        }
    }
}

/// Persisted prefix-pick memory so frequently chosen suggestions surface first the next time
/// those first letter(s) are typed. Shared with the SwiftUI app through the
/// `inlineMentionMemory` preference.
#[derive(Debug, Clone, Default)]
pub struct InlineMentionMemoryStore {
    entries: Vec<MemoryEntry>,
}

impl InlineMentionMemoryStore {
    const MAX_ENTRIES: usize = 250;
    /// `UserDefaultsKeys.inlineMentionMemory`.
    pub const DEFAULTS_KEY: &'static str = "inlineMentionMemory";
    /// Rust's former store, read once as a migration source.
    const LEGACY_FILE: &'static str = "inline_mention_memory.json";

    pub fn load() -> Self {
        let defaults = crate::swift_defaults::shared();
        if defaults.get(Self::DEFAULTS_KEY).is_some() {
            let entries = defaults
                .json::<Vec<SwiftMemoryEntry>>(Self::DEFAULTS_KEY)
                .unwrap_or_default()
                .into_iter()
                .map(MemoryEntry::from)
                .collect();
            return Self { entries };
        }
        // One-time migration from the legacy Rust file.
        let legacy = std::fs::read_to_string(app_config_dir().join(Self::LEGACY_FILE))
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<MemoryEntry>>(&t).ok())
            .unwrap_or_default();
        let store = Self { entries: legacy };
        if !store.entries.is_empty() {
            store.save();
        }
        store
    }

    pub fn save(&self) {
        let encoded: Vec<SwiftMemoryEntry> = self.entries.iter().map(SwiftMemoryEntry::from).collect();
        let _ = crate::swift_defaults::shared().set_json(Self::DEFAULTS_KEY, &encoded);
    }

    pub fn scores(
        &self,
        kind: InlineMentionTriggerKind,
        query: &str,
    ) -> HashMap<String, InlineMentionMemoryScore> {
        let norm_prefix = search_fold_key(query);
        if norm_prefix.is_empty() {
            return HashMap::new();
        }
        let mut out = HashMap::new();
        for e in &self.entries {
            if e.kind == kind && e.prefix == norm_prefix {
                out.insert(
                    e.normalized_value.clone(),
                    InlineMentionMemoryScore {
                        count: e.count,
                        last_used_unix: e.last_used_unix,
                    },
                );
            }
        }
        out
    }

    /// Records a user pick for the typed query prefix (and its leading 1..=4 char sub-prefixes).
    pub fn record_selection(
        &mut self,
        kind: InlineMentionTriggerKind,
        query: &str,
        memory_key: &str,
    ) {
        self.record_selection_at(kind, query, memory_key, Utc::now().timestamp());
    }

    pub fn record_selection_at(
        &mut self,
        kind: InlineMentionTriggerKind,
        query: &str,
        memory_key: &str,
        now_unix: i64,
    ) {
        let norm_query = search_fold_key(query);
        let norm_val = memory_key
            .split('|')
            .map(canonical_keyword_key)
            .collect::<Vec<_>>()
            .join("|");
        if norm_query.is_empty() || norm_val.is_empty() {
            return;
        }

        let chars: Vec<char> = norm_query.chars().collect();
        let mut prefixes = Vec::new();
        for len in 1..=chars.len().min(4) {
            prefixes.push(chars[..len].iter().collect::<String>());
        }
        if chars.len() > 4 {
            prefixes.push(norm_query);
        }

        for prefix in prefixes {
            if let Some(existing) = self.entries.iter_mut().find(|e| {
                e.kind == kind && e.prefix == prefix && e.normalized_value == norm_val
            }) {
                existing.count = existing.count.saturating_add(1);
                existing.last_used_unix = now_unix;
            } else {
                self.entries.push(MemoryEntry {
                    kind,
                    prefix,
                    normalized_value: norm_val.clone(),
                    count: 1,
                    last_used_unix: now_unix,
                });
            }
        }

        if self.entries.len() > Self::MAX_ENTRIES {
            self.entries
                .sort_by(|a, b| b.last_used_unix.cmp(&a.last_used_unix));
            self.entries.truncate(Self::MAX_ENTRIES);
        }
    }
}

const ALLOWED_PRECEDING_PUNCT: &[char] = &[
    '(', '[', '{', '"', '\'', '“', '‘', '«', '-', '—', '–', '/', ':',
];
const ALLOWED_FOLLOWING_PUNCT: &[char] = &[
    '.', ',', '!', '?', ';', ':', ')', ']', '}', '"', '\'', '”', '’', '»', '-', '—', '–', '/',
];

/// Detects an active single-word `@query` or `#query` immediately before `cursor_byte`.
/// Returns `None` when the caret is after whitespace, inside an email/word (`a@b.com`, `C#`),
/// mid-token before trailing word characters (PR #165), or out of bounds.
pub fn active_inline_mention_query(text: &str, cursor_byte: usize) -> Option<InlineMentionQuery> {
    if cursor_byte == 0 || cursor_byte > text.len() || !text.is_char_boundary(cursor_byte) {
        return None;
    }

    if cursor_byte < text.len()
        && let Some(next_ch) = text[cursor_byte..].chars().next()
    {
        let valid_following =
            next_ch.is_whitespace() || ALLOWED_FOLLOWING_PUNCT.contains(&next_ch);
        if !valid_following {
            return None;
        }
    }

    let prefix = &text[..cursor_byte];
    // Walk backwards to last whitespace/newline
    let mut token_start = 0usize;
    for (idx, ch) in prefix.char_indices().rev() {
        if ch.is_whitespace() {
            token_start = idx + ch.len_utf8();
            break;
        }
    }

    // Advance past allowed opening punctuation before `@` or `#` (e.g. `(@jonas`, `"#oslo`).
    let mut trigger_byte = token_start;
    while trigger_byte < prefix.len() {
        let ch = prefix[trigger_byte..].chars().next()?;
        if ch == '@' || ch == '#' {
            break;
        }
        if ALLOWED_PRECEDING_PUNCT.contains(&ch) {
            trigger_byte += ch.len_utf8();
        } else {
            return None;
        }
    }

    if trigger_byte >= prefix.len() {
        return None;
    }
    let trigger_ch = prefix[trigger_byte..].chars().next()?;
    let kind = match trigger_ch {
        '@' => InlineMentionTriggerKind::Person,
        '#' => InlineMentionTriggerKind::Keyword,
        _ => return None,
    };

    if trigger_byte > 0 {
        let before = prefix[..trigger_byte].chars().next_back()?;
        if !before.is_whitespace() && !ALLOWED_PRECEDING_PUNCT.contains(&before) {
            return None;
        }
    }

    let query_start = trigger_byte + trigger_ch.len_utf8();
    let query = prefix[query_start..].to_string();
    Some(InlineMentionQuery {
        kind,
        start_byte: trigger_byte,
        end_byte: cursor_byte,
        query,
    })
}

/// Which list is missing when an `@` / `#` mention has no candidate source at all (PR #169).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InlineMentionMissingListKind {
    /// No person names / autocomplete sources exist for `@` mentions.
    PersonNames,
    /// No keyword lists / autocomplete sources exist for `#` mentions.
    Keywords,
    /// Approved Keywords is in strict mode and its list is empty.
    ApprovedKeywords,
}

impl InlineMentionMissingListKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::PersonNames => tr!("No person names list"),
            Self::Keywords => tr!("No keyword list"),
            Self::ApprovedKeywords => tr!("Approved keywords list is empty"),
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::PersonNames => tr!("Add a Person Names list in Settings to tag people with @."),
            Self::Keywords => tr!("Add or enable a keyword list in Settings to tag keywords with #."),
            Self::ApprovedKeywords => {
                tr!("Add entries in Settings to tag keywords with # while strict mode is on.")
            }
        }
    }

    pub fn settings_link_title(self) -> &'static str {
        match self {
            Self::PersonNames => tr!("Open Person Names Settings"),
            Self::Keywords => tr!("Open Keywords Settings"),
            Self::ApprovedKeywords => tr!("Open Approved Keywords Settings"),
        }
    }
}

/// Outcome of an inline mention lookup: suggestions, a populated list with no match, or a
/// missing/empty list source (the only case that shows the Settings hint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineMentionLookupResult {
    Matches(Vec<InlineMentionMatch>),
    NoMatches,
    MissingList(InlineMentionMissingListKind),
}

/// Ranks `candidates` like [`rank_inline_mentions`] while distinguishing an empty candidate
/// source (`MissingList`) from a non-matching query against a populated list (`NoMatches`).
/// Pass `missing_list_kind_if_empty = None` while a source is still loading so no false
/// missing-list hint is shown.
pub fn lookup_inline_mentions(
    kind: InlineMentionTriggerKind,
    query: &str,
    candidates: &[InlineMentionCandidate],
    memory_scores: &HashMap<String, InlineMentionMemoryScore>,
    limit: usize,
    missing_list_kind_if_empty: Option<InlineMentionMissingListKind>,
) -> InlineMentionLookupResult {
    if candidates.is_empty() {
        return match missing_list_kind_if_empty {
            Some(missing) => InlineMentionLookupResult::MissingList(missing),
            None => InlineMentionLookupResult::NoMatches,
        };
    }
    let ranked = rank_inline_mentions(kind, query, candidates, memory_scores, limit);
    if ranked.is_empty() {
        InlineMentionLookupResult::NoMatches
    } else {
        InlineMentionLookupResult::Matches(ranked)
    }
}

/// The `@all` row: everyone in the photo as one text, and all of them tagged on Enter.
/// Confirmed people with a known position come first, left to right, then the others in
/// Person Shown (`InlineMentionService.everyoneInPhotoCandidate`, e6e0d308).
pub fn everyone_in_photo_candidate<F: AsRef<str>, P: AsRef<str>>(
    face_names: &[F],
    person_shown: &[P],
    style: &CaptionNameListStyle,
    original_order: usize,
) -> Option<InlineMentionCandidate> {
    let mut seen = HashSet::new();
    let names: Vec<String> = face_names
        .iter()
        .map(|n| n.as_ref())
        .chain(person_shown.iter().map(|n| n.as_ref()))
        .map(str::trim)
        .filter(|n| !n.is_empty() && seen.insert(canonical_keyword_key(n)))
        .map(str::to_string)
        .collect();
    // A single name is already its own row; `@all` still finds it when it is a face.
    if names.len() <= 1 && face_names.is_empty() {
        return None;
    }
    let text = crate::caption_names::joined(&names, style)?;
    let count = names.len();
    Some(
        InlineMentionCandidate::person(text, None, 1, tr!("%lld in photo", count), original_order)
            .with_codes(&["all"], Some(tr!("All").to_string()))
            .as_macro(names, count > 1),
    )
}

/// A confirmed person in the photo, in left-to-right order, as the mention engine needs it.
/// Filled by `caption_people::confirmed_people`; `located_by_number` marks a player placed
/// by a confirmed jersey number with no named face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedMentionPerson {
    pub name: String,
    pub located_by_number: bool,
}

/// One numbered entry of the folder priority list (Mission people, then roster players, then
/// staff) as the mention engine and the Person Shown priority strip see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionSlot {
    pub slot_number: usize,
    pub name: String,
    /// Optional title / role shown with the name.
    pub title: Option<String>,
    /// Primary roster tag (`"vg7"`), once teams carry tagging keys (work item M7).
    pub roster_tag: Option<String>,
    /// `["<slot_number>"]` followed by any roster codes.
    pub shortcut_codes: Vec<String>,
    /// `"Mission"`, `"Roster"` or `"Staff"`.
    pub source_badge: String,
}

impl MentionSlot {
    pub const STAFF_BADGE: &'static str = "Staff";

    /// A slot with only its number as a code (test fixtures; live slots come from `folder_slots`).
    #[cfg(test)]
    pub fn numbered(slot_number: usize, name: impl Into<String>, source_badge: &str) -> Self {
        Self {
            slot_number,
            name: name.into(),
            title: None,
            roster_tag: None,
            shortcut_codes: vec![slot_number.to_string()],
            source_badge: source_badge.to_string(),
        }
    }

    /// `"N"`, or `"N · tag"` with a roster tag.
    pub fn slot_badge(&self) -> String {
        match self.roster_tag.as_deref().map(str::trim) {
            Some(tag) if !tag.is_empty() => format!("{} · {tag}", self.slot_number),
            _ => self.slot_number.to_string(),
        }
    }

    pub fn is_staff(&self) -> bool {
        self.source_badge == Self::STAFF_BADGE
    }

    /// The first `limit` slots plus any staff beyond them: staff sort after every player, so a
    /// plain cut-off would always hide them (0375b71d).
    pub fn visible(slots: &[MentionSlot], limit: usize) -> Vec<MentionSlot> {
        slots
            .iter()
            .enumerate()
            .filter(|(i, s)| *i < limit || s.is_staff())
            .map(|(_, s)| s.clone())
            .collect()
    }

    /// The typed query (an optional leading `@`) is exactly one of this slot's codes.
    pub fn matches_code_exactly(&self, raw_query: &str) -> bool {
        let q = raw_query.trim().trim_start_matches('@').to_lowercase();
        !q.is_empty() && self.shortcut_codes.iter().any(|c| *c == q)
    }

    /// The typed query matches a code (exactly or as a prefix) or part of the name.
    pub fn matches_query(&self, raw_query: &str) -> bool {
        let q = raw_query.trim().trim_start_matches('@').to_lowercase();
        if q.is_empty() {
            return false;
        }
        if self.shortcut_codes.iter().any(|c| c.starts_with(&q)) {
            return true;
        }
        let folded = search_fold_key(&q);
        !folded.is_empty() && search_fold_key(&self.name).contains(&folded)
    }
}

/// Face rows (`@f1`…, badge `F1`…) and the `@lr` macro row for confirmed people in
/// left-to-right order (MP:1294-1330). Empty without confirmed people.
pub fn face_mention_candidates(
    people: &[ConfirmedMentionPerson],
    style: &CaptionNameListStyle,
    order: &mut usize,
) -> Vec<InlineMentionCandidate> {
    let names: Vec<&str> = people.iter().map(|p| p.name.as_str()).collect();
    let unique = crate::caption_names::unique_left_to_right_names(&names);
    let mut out = Vec::new();
    if unique.is_empty() {
        return out;
    }
    for (i, name) in unique.iter().enumerate() {
        let by_number = people
            .iter()
            .any(|p| p.located_by_number && p.name.trim() == name);
        let label = if by_number { tr!("Number · L→R") } else { tr!("Face · L→R") };
        out.push(
            InlineMentionCandidate::person(name.clone(), None, 0, label, *order)
                .with_codes(&[format!("f{}", i + 1)], Some(format!("F{}", i + 1))),
        );
        *order += 1;
    }
    if let Some(text) = crate::caption_names::format(&unique, style, true) {
        let n = unique.len();
        let label = if n == 1 { tr!("1 person").to_string() } else { tr!("%lld people", n) };
        out.push(
            InlineMentionCandidate::person(text, None, 0, label, *order)
                .with_codes(&["lr"], Some("L→R".to_string()))
                .as_macro(unique, false),
        );
        *order += 1;
    }
    out
}

/// Rows for the folder priority slots (source priority 2, labelled by their badge or "Mission").
pub fn slot_mention_candidates(
    slots: &[MentionSlot],
    order: &mut usize,
) -> Vec<InlineMentionCandidate> {
    slots
        .iter()
        .map(|slot| {
            let label = if slot.source_badge.is_empty() {
                tr!("Mission").to_string()
            } else {
                // Badges stay English in the slot (`is_staff` compares them); show them translated.
                crate::l10n::tr(&slot.source_badge).to_string()
            };
            let c = InlineMentionCandidate::person(slot.name.clone(), slot.title.clone(), 2, label, *order)
                .with_codes(&slot.shortcut_codes, Some(slot.slot_badge()));
            *order += 1;
            c
        })
        .collect()
}

/// Everything the `@` person list is built from, in SwiftUI's source order (MP:1284-1400).
pub struct PersonMentionSources<'a> {
    /// Confirmed people in left-to-right order (faces / jersey numbers, work item M4).
    pub confirmed_people: &'a [ConfirmedMentionPerson],
    pub person_shown: &'a [String],
    /// Folder priority slots (Mission, roster, staff; roster codes arrive with work item M7).
    pub folder_slots: &'a [MentionSlot],
    /// Person Names rows, already carrying titles, synonyms and tree paths.
    pub person_names: Vec<InlineMentionCandidate>,
    /// Person Shown quick list (SwiftUI "Quick list"); Rust has none yet.
    pub quick_list: &'a [String],
    pub known_people: &'a [String],
    /// Rust-only: Person Shown values used elsewhere in the folder.
    pub folder_people: &'a [String],
    /// `canonical_keyword_key(name or synonym)` → Person Names title.
    pub titles: &'a HashMap<String, String>,
    pub style: &'a CaptionNameListStyle,
}

/// Person candidates with SwiftUI's source priorities: faces and `@lr` 0, In photo and the
/// everyone row 1, folder slots 2, Person Names 3, quick list 4, Known People 5, Folder 6.
pub fn person_mention_candidates(sources: PersonMentionSources<'_>) -> Vec<InlineMentionCandidate> {
    let title_for = |name: &str| sources.titles.get(&canonical_keyword_key(name)).cloned();
    let mut order = 0usize;
    let mut out = face_mention_candidates(sources.confirmed_people, sources.style, &mut order);
    let face_names = crate::caption_names::unique_left_to_right_names(
        &sources
            .confirmed_people
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
    );
    for name in sources.person_shown {
        out.push(InlineMentionCandidate::person(
            name.clone(),
            title_for(name),
            1,
            tr!("In photo"),
            order,
        ));
        order += 1;
    }
    if let Some(everyone) =
        everyone_in_photo_candidate(&face_names, sources.person_shown, sources.style, order)
    {
        out.push(everyone);
        order += 1;
    }
    for mut slot in slot_mention_candidates(sources.folder_slots, &mut order) {
        if slot.title.is_none() {
            slot.title = title_for(&slot.canonical_value);
        }
        out.push(slot);
    }
    for mut row in sources.person_names {
        row.source_priority = 3;
        row.original_order = order;
        out.push(row);
        order += 1;
    }
    for (list, priority, label) in [
        (sources.quick_list, 4, tr!("Quick list")),
        (sources.known_people, 5, tr!("Known People")),
        (sources.folder_people, 6, tr!("Folder")),
    ] {
        for name in list {
            out.push(InlineMentionCandidate::person(
                name.clone(),
                title_for(name),
                priority,
                label,
                order,
            ));
            order += 1;
        }
    }
    out
}

/// Trailing ASCII digits of a code as a number (`"vg11"` → 11), or `u64::MAX` without digits.
fn trailing_numeric_sort_key(code: &str) -> u64 {
    let digits: String = code
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse::<u64>().unwrap_or(u64::MAX)
}

/// Deduplicates, merges across sources, filters by `query` (shortcut codes first, then
/// names/keywords, then person title-only matches), boosts learned prefix memory scores, and
/// returns up to `limit` matches (`InlineMentionService.rank`).
pub fn rank_inline_mentions(
    kind: InlineMentionTriggerKind,
    query: &str,
    candidates: &[InlineMentionCandidate],
    memory_scores: &HashMap<String, InlineMentionMemoryScore>,
    limit: usize,
) -> Vec<InlineMentionMatch> {
    if limit == 0 {
        return Vec::new();
    }

    struct Merged {
        dedup_key: String,
        canonical_name_key: String,
        search_name_key: String,
        canonical_value: String,
        title: Option<String>,
        synonyms: Vec<String>,
        folded_synonyms: HashSet<String>,
        context_path: Option<String>,
        expansion_values: Option<Vec<String>>,
        related_keywords: Vec<String>,
        category_keywords: Vec<String>,
        shortcut_codes: Vec<String>,
        folded_shortcut_codes: HashSet<String>,
        slot_badge: Option<String>,
        metadata_person_names: Option<Vec<String>>,
        is_code_triggered_only: bool,
        is_listed_without_query: bool,
        source_priority: usize,
        source_label: String,
        original_order: usize,
    }

    fn merge_candidate(cand: &InlineMentionCandidate, display: &str, existing: &mut Merged) {
        if cand.source_priority < existing.source_priority {
            existing.source_priority = cand.source_priority;
            existing.source_label = cand.source_label.clone();
            existing.canonical_value = display.to_string();
            existing.original_order = existing.original_order.min(cand.original_order);
            if let Some(ref badge) = cand.slot_badge {
                existing.slot_badge = Some(badge.clone());
            }
        } else if existing.slot_badge.is_none()
            && let Some(ref badge) = cand.slot_badge
        {
            existing.slot_badge = Some(badge.clone());
        }
        if existing.title.is_none()
            && let Some(ref t) = cand.title
        {
            existing.title = Some(t.clone());
        }
        if existing.context_path.is_none()
            && let Some(ref cp) = cand.context_path
        {
            existing.context_path = Some(cp.clone());
        }
        if existing.expansion_values.is_none()
            && let Some(ref ev) = cand.expansion_values
        {
            existing.expansion_values = Some(ev.clone());
        }
        if existing.related_keywords.is_empty() && !cand.related_keywords.is_empty() {
            existing.related_keywords = cand.related_keywords.clone();
        }
        if existing.category_keywords.is_empty() && !cand.category_keywords.is_empty() {
            existing.category_keywords = cand.category_keywords.clone();
        }
        if existing.metadata_person_names.is_none()
            && let Some(ref names) = cand.metadata_person_names
        {
            existing.metadata_person_names = Some(names.clone());
        }
        existing.is_code_triggered_only &= cand.is_code_triggered_only;
        for code in &cand.shortcut_codes {
            let fold = search_fold_key(code);
            if !fold.is_empty() && existing.folded_shortcut_codes.insert(fold.clone()) {
                existing.shortcut_codes.push(fold);
            }
        }
        for syn in &cand.synonyms {
            let fold = search_fold_key(syn);
            if !fold.is_empty() && existing.folded_synonyms.insert(fold) {
                existing.synonyms.push(syn.clone());
            }
        }
    }

    fn make_merged(
        dedup_key: String,
        name_key: String,
        search_key: String,
        display: &str,
        cand: &InlineMentionCandidate,
        idx: usize,
    ) -> Merged {
        let mut unique_syns = Vec::new();
        let mut folded_syns = HashSet::new();
        for syn in &cand.synonyms {
            let f = search_fold_key(syn);
            if !f.is_empty() && folded_syns.insert(f) {
                unique_syns.push(syn.clone());
            }
        }
        let mut unique_codes = Vec::new();
        let mut folded_codes = HashSet::new();
        for code in &cand.shortcut_codes {
            let f = search_fold_key(code);
            if !f.is_empty() && folded_codes.insert(f.clone()) {
                unique_codes.push(f);
            }
        }
        Merged {
            dedup_key,
            canonical_name_key: name_key,
            search_name_key: search_key,
            canonical_value: display.to_string(),
            title: cand.title.clone(),
            synonyms: unique_syns,
            folded_synonyms: folded_syns,
            context_path: cand.context_path.clone(),
            expansion_values: cand.expansion_values.clone(),
            related_keywords: cand.related_keywords.clone(),
            category_keywords: cand.category_keywords.clone(),
            shortcut_codes: unique_codes,
            folded_shortcut_codes: folded_codes,
            slot_badge: cand.slot_badge.clone(),
            metadata_person_names: cand.metadata_person_names.clone(),
            is_code_triggered_only: cand.is_code_triggered_only,
            is_listed_without_query: cand.is_listed_without_query,
            source_priority: cand.source_priority,
            source_label: cand.source_label.clone(),
            original_order: if cand.original_order == 0 {
                idx
            } else {
                cand.original_order
            },
        }
    }

    let mut merged_by_key: HashMap<String, Merged> = HashMap::new();
    let mut structured_keys_by_name: HashMap<String, Vec<String>> = HashMap::new();
    let mut flat_keyword_candidates_by_name: HashMap<String, Vec<(&InlineMentionCandidate, String)>> =
        HashMap::new();
    let mut keys_in_order: Vec<String> = Vec::new();

    for (idx, cand) in candidates.iter().enumerate() {
        if cand.kind != kind {
            continue;
        }
        let display = cand.canonical_value.trim();
        if display.is_empty() {
            continue;
        }
        let name_key = canonical_keyword_key(display);
        let search_key = search_fold_key(display);
        if name_key.is_empty() || search_key.is_empty() {
            continue;
        }

        let canonical_path = cand
            .context_path
            .as_deref()
            .map(canonical_keyword_key)
            .filter(|s| !s.is_empty());
        let is_structured_kw = kind == InlineMentionTriggerKind::Keyword
            && (canonical_path.is_some() || cand.expansion_values.is_some());
        let desired_key = if cand.metadata_person_names.is_some() {
            let code_tag = cand
                .shortcut_codes
                .first()
                .cloned()
                .unwrap_or_else(|| name_key.clone());
            format!("<macro>|{code_tag}")
        } else if is_structured_kw {
            if let Some(ref cp) = canonical_path {
                format!("{name_key}|{cp}")
            } else {
                format!("{name_key}|<root>")
            }
        } else {
            name_key.clone()
        };

        if kind == InlineMentionTriggerKind::Keyword && !is_structured_kw {
            flat_keyword_candidates_by_name
                .entry(name_key.clone())
                .or_default()
                .push((cand, display.to_string()));
        }

        if let Some(existing) = merged_by_key.get_mut(&desired_key) {
            merge_candidate(cand, display, existing);
        } else if kind == InlineMentionTriggerKind::Keyword
            && !is_structured_kw
            && let Some(existing_keys) = structured_keys_by_name.get(&name_key)
            && !existing_keys.is_empty()
        {
            for k in existing_keys {
                if let Some(existing) = merged_by_key.get_mut(k) {
                    merge_candidate(cand, display, existing);
                }
            }
        } else if is_structured_kw {
            let mut entry = make_merged(
                desired_key.clone(),
                name_key.clone(),
                search_key,
                display,
                cand,
                idx,
            );
            if let Some(earlier_flat) = flat_keyword_candidates_by_name.get(&name_key) {
                for (flat_cand, flat_disp) in earlier_flat {
                    merge_candidate(flat_cand, flat_disp, &mut entry);
                }
            }
            merged_by_key.insert(desired_key.clone(), entry);
            if merged_by_key.remove(&name_key).is_some() {
                if let Some(pos) = keys_in_order.iter().position(|k| k == &name_key) {
                    keys_in_order[pos] = desired_key.clone();
                } else {
                    keys_in_order.push(desired_key.clone());
                }
            } else {
                keys_in_order.push(desired_key.clone());
            }
            structured_keys_by_name
                .entry(name_key)
                .or_default()
                .push(desired_key);
        } else {
            merged_by_key.insert(
                desired_key.clone(),
                make_merged(
                    desired_key.clone(),
                    name_key,
                    search_key,
                    display,
                    cand,
                    idx,
                ),
            );
            keys_in_order.push(desired_key);
        }
    }

    let needle = search_fold_key(query);
    struct Scored<'a> {
        merged: &'a Merged,
        /// -1 = exact shortcut code, 0 = code prefix / name / keyword (or unfiltered),
        /// 1 = title-only match.
        match_class: i8,
        /// 0 = full prefix / numeric code prefix, 1 = word prefix / macro or letter code
        /// prefix, 2 = substring / synonym.
        match_tier: u8,
        matched_by_code: bool,
        code_numeric_sort: u64,
        matched_code_len: usize,
        memory_count: u32,
        memory_last_used: i64,
    }
    impl<'a> Scored<'a> {
        fn text(
            merged: &'a Merged,
            match_class: i8,
            match_tier: u8,
            memory: Option<InlineMentionMemoryScore>,
        ) -> Self {
            Self {
                merged,
                match_class,
                match_tier,
                matched_by_code: false,
                code_numeric_sort: u64::MAX,
                matched_code_len: usize::MAX,
                memory_count: memory.map(|m| m.count).unwrap_or(0),
                memory_last_used: memory.map(|m| m.last_used_unix).unwrap_or(i64::MIN),
            }
        }

        fn code(merged: &'a Merged, match_class: i8, match_tier: u8, code: &str) -> Self {
            Self {
                merged,
                match_class,
                match_tier,
                matched_by_code: true,
                code_numeric_sort: trailing_numeric_sort_key(code),
                matched_code_len: code.chars().count(),
                memory_count: 0,
                memory_last_used: i64::MIN,
            }
        }
    }

    let mut scored: Vec<Scored<'_>> = Vec::with_capacity(keys_in_order.len());
    for dedup_key in &keys_in_order {
        let Some(item) = merged_by_key.get(dedup_key) else {
            continue;
        };
        if needle.is_empty() {
            if item.is_code_triggered_only && !item.is_listed_without_query {
                continue;
            }
            scored.push(Scored::text(item, 0, 0, None));
            continue;
        }
        let memory = memory_scores
            .get(dedup_key)
            .or_else(|| {
                item.context_path
                    .as_deref()
                    .filter(|p| !p.is_empty())
                    .and_then(|p| {
                        memory_scores.get(&format!(
                            "{}|{}",
                            item.search_name_key,
                            search_fold_key(p)
                        ))
                    })
            })
            .or_else(|| memory_scores.get(&item.canonical_name_key))
            .or_else(|| memory_scores.get(&item.search_name_key))
            .copied();

        // Shortcut codes (`@1`, `@12`, `@f1`, `@h7`, `@vg7`, `@lr`, `@all`).
        if let Some(code) = item.shortcut_codes.iter().find(|c| **c == needle) {
            scored.push(Scored::code(item, -1, 0, code));
            continue;
        }
        if let Some(code) = item.shortcut_codes.iter().find(|c| c.starts_with(&needle)) {
            // Macro codes wait at tier 1 on a partial prefix so `@a` doesn't crowd out
            // "Anders"; numeric / roster / face prefixes (`@1`, `@f`, `@vg`) rank by number.
            let numeric = code.chars().last().is_some_and(|c| c.is_ascii_digit());
            let tier = if item.is_code_triggered_only || !numeric { 1 } else { 0 };
            scored.push(Scored::code(item, 0, tier, code));
            continue;
        }
        if item.is_code_triggered_only {
            continue;
        }

        let key = &item.search_name_key;
        let words = key.split(|c: char| c.is_whitespace() || c == '-' || c == '/');
        if key.starts_with(&needle) {
            scored.push(Scored::text(item, 0, 0, memory));
        } else if words.clone().any(|w| w.starts_with(&needle)) {
            scored.push(Scored::text(item, 0, 1, memory));
        } else if key.contains(&needle) || item.folded_synonyms.iter().any(|s| s.contains(&needle))
        {
            scored.push(Scored::text(item, 0, 2, memory));
        } else if kind == InlineMentionTriggerKind::Person
            && let Some(ref title) = item.title
        {
            let norm_title = search_fold_key(title);
            let title_words = norm_title.split(|c: char| c.is_whitespace() || c == '-' || c == '/');
            if norm_title.starts_with(&needle)
                || title_words.clone().any(|w| w.starts_with(&needle))
            {
                scored.push(Scored::text(item, 1, 0, memory));
            } else if norm_title.contains(&needle) {
                scored.push(Scored::text(item, 1, 1, memory));
            }
        }
    }

    scored.sort_by(|a, b| {
        // 1. Exact code (-1) → names / code prefixes (0) → title-only matches (1).
        a.match_class.cmp(&b.match_class).then_with(|| {
            if a.matched_by_code && b.matched_by_code {
                // 2. Both matched by code: numerically (`1` < `10`, `f1` < `f2`, `vg7` < `vg11`).
                return a
                    .match_tier
                    .cmp(&b.match_tier)
                    .then_with(|| a.code_numeric_sort.cmp(&b.code_numeric_sort))
                    .then_with(|| a.matched_code_len.cmp(&b.matched_code_len))
                    .then_with(|| a.merged.source_priority.cmp(&b.merged.source_priority))
                    .then_with(|| a.merged.original_order.cmp(&b.merged.original_order));
            }
            // 3. Learned memory, 4. tighter textual match, 5. source, 6. order / name.
            b.memory_count
                .cmp(&a.memory_count)
                .then_with(|| {
                    if a.memory_count > 0 {
                        b.memory_last_used.cmp(&a.memory_last_used)
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| a.match_tier.cmp(&b.match_tier))
                .then_with(|| a.merged.source_priority.cmp(&b.merged.source_priority))
                .then_with(|| a.merged.original_order.cmp(&b.merged.original_order))
                .then_with(|| a.merged.search_name_key.cmp(&b.merged.search_name_key))
        })
    });

    // Many people in the photo must not push the row that inserts them all out of the list.
    if needle.is_empty()
        && let Some(index) = scored.iter().position(|s| s.merged.is_listed_without_query)
        && index >= limit
    {
        let row = scored.remove(index);
        scored.insert(limit - 1, row);
    }

    scored
        .into_iter()
        .take(limit)
        .map(|s| InlineMentionMatch {
            id: format!("{}:{}", kind.raw_str(), s.merged.dedup_key),
            kind,
            canonical_value: s.merged.canonical_value.clone(),
            title: s.merged.title.clone(),
            context_path: s.merged.context_path.clone(),
            expansion_values: s.merged.expansion_values.clone(),
            related_keywords: s.merged.related_keywords.clone(),
            category_keywords: s.merged.category_keywords.clone(),
            slot_badge: s.merged.slot_badge.clone(),
            shortcut_codes: s.merged.shortcut_codes.clone(),
            metadata_person_names: s.merged.metadata_person_names.clone(),
            source_label: s.merged.source_label.clone(),
            matched_by_title: s.match_class == 1,
            matched_by_code: s.matched_by_code,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_query_detects_mentions_and_rejects_emails_and_mid_token_carets() {
        let q = active_inline_mention_query("Meeting with @sto", 17).unwrap();
        assert_eq!(q.kind, InlineMentionTriggerKind::Person);
        assert_eq!(q.query, "sto");
        assert_eq!(&"Meeting with @sto"[q.start_byte..q.end_byte], "@sto");

        // Opening punctuation allowed
        let q2 = active_inline_mention_query("(@jonas)", 7).unwrap();
        assert_eq!(q2.query, "jonas");

        // Email rejected
        assert!(active_inline_mention_query("user@example.com", 16).is_none());
        // Mid-token before word character rejected (PR #165)
        assert!(active_inline_mention_query("@jonas", 3).is_none());
        // Allowed before punctuation
        let q3 = active_inline_mention_query("@jonas,", 6).unwrap();
        assert_eq!(q3.query, "jonas");
    }

    #[test]
    fn diacritic_preserving_identity_keeps_pal_and_paal_distinct_while_folding_search() {
        let cands = vec![
            InlineMentionCandidate::person("Pål Hansen", None, 2, "Structured", 0),
            InlineMentionCandidate::person("Pal Hansen", None, 2, "Structured", 1),
        ];
        let matches = rank_inline_mentions(
            InlineMentionTriggerKind::Person,
            "pal",
            &cands,
            &HashMap::new(),
            8,
        );
        assert_eq!(matches.len(), 2);
    }

    #[test]
    fn homonymous_keywords_stay_distinct_and_inherit_approved_metadata() {
        let mut brann_sport = InlineMentionCandidate::keyword("Brann", 2, "Structured", 1);
        brann_sport.context_path = Some("sport › fotball".to_string());
        brann_sport.expansion_values = Some(vec!["sport".into(), "fotball".into(), "Brann".into()]);

        let mut brann_fire = InlineMentionCandidate::keyword("brann", 2, "Structured", 2);
        brann_fire.context_path = Some("ulykke".to_string());
        brann_fire.expansion_values = Some(vec!["ulykke".into(), "brann".into()]);

        let approved = InlineMentionCandidate::keyword("Brann", 0, "Approved", 0);

        let matches = rank_inline_mentions(
            InlineMentionTriggerKind::Keyword,
            "brann",
            &[approved, brann_sport, brann_fire],
            &HashMap::new(),
            8,
        );
        assert_eq!(matches.len(), 2);
        assert!(matches.iter().all(|m| m.source_label == "Approved"));
    }

    #[test]
    fn person_mention_confirm_actions_and_prefix_memory() {
        let cands = vec![
            InlineMentionCandidate::person(
                "Jonas Gahr Støre",
                Some("statsminister".into()),
                2,
                "Structured",
                0,
            ),
            InlineMentionCandidate::person(
                "Jørgen Oksvold",
                Some("innsatsleder".into()),
                2,
                "Structured",
                1,
            ),
        ];
        let mut mem = InlineMentionMemoryStore::default();
        mem.record_selection_at(
            InlineMentionTriggerKind::Person,
            "j",
            &canonical_keyword_key("Jørgen Oksvold"),
            100,
        );
        let scores = mem.scores(InlineMentionTriggerKind::Person, "j");
        let ranked = rank_inline_mentions(InlineMentionTriggerKind::Person, "j", &cands, &scores, 8);
        assert_eq!(ranked[0].canonical_value, "Jørgen Oksvold");
        assert_eq!(
            ranked[0].insertion_text(InlineMentionConfirmAction::Space),
            "Jørgen Oksvold "
        );
        assert_eq!(
            ranked[0].insertion_text(InlineMentionConfirmAction::Enter),
            "innsatsleder Jørgen Oksvold"
        );
        assert_eq!(
            ranked[0].insertion_text(InlineMentionConfirmAction::Tab),
            "innsatsleder"
        );
        assert!(ranked[0].adds_to_metadata(InlineMentionConfirmAction::Enter));
        assert!(!ranked[0].adds_to_metadata(InlineMentionConfirmAction::Space));
        assert!(!ranked[0].adds_to_metadata(InlineMentionConfirmAction::Tab));
    }

    #[test]
    fn lookup_distinguishes_missing_lists_from_non_matching_queries() {
        use InlineMentionLookupResult as R;
        use InlineMentionMissingListKind as M;
        let none = HashMap::new();
        let person = InlineMentionTriggerKind::Person;
        let keyword = InlineMentionTriggerKind::Keyword;

        // Missing list: empty candidate source.
        assert_eq!(
            lookup_inline_mentions(person, "", &[], &none, 8, Some(M::PersonNames)),
            R::MissingList(M::PersonNames)
        );
        assert_eq!(
            lookup_inline_mentions(keyword, "pol", &[], &none, 8, Some(M::Keywords)),
            R::MissingList(M::Keywords)
        );
        assert_eq!(
            lookup_inline_mentions(keyword, "", &[], &none, 8, Some(M::ApprovedKeywords)),
            R::MissingList(M::ApprovedKeywords)
        );
        // Still loading: no missing-list kind, so no false hint.
        assert_eq!(lookup_inline_mentions(person, "", &[], &none, 8, None), R::NoMatches);

        // No matches: populated list, non-matching query.
        let populated = vec![InlineMentionCandidate::person(
            "Jonas Gahr Støre",
            None,
            2,
            "Person Names",
            0,
        )];
        assert_eq!(
            lookup_inline_mentions(person, "zzz", &populated, &none, 8, Some(M::PersonNames)),
            R::NoMatches
        );

        // Matches.
        match lookup_inline_mentions(person, "jon", &populated, &none, 8, Some(M::PersonNames)) {
            R::Matches(matches) => {
                let names: Vec<&str> = matches.iter().map(|m| m.canonical_value.as_str()).collect();
                assert_eq!(names, vec!["Jonas Gahr Støre"]);
            }
            other => panic!("expected matches, got {other:?}"),
        }
    }

    fn person_with_codes(
        name: &str,
        codes: &[&str],
        badge: &str,
        priority: usize,
        label: &str,
        order: usize,
    ) -> InlineMentionCandidate {
        InlineMentionCandidate::person(name, None, priority, label, order)
            .with_codes(codes, Some(badge.to_string()))
    }

    fn rank_names(query: &str, cands: &[InlineMentionCandidate]) -> Vec<String> {
        rank_inline_mentions(InlineMentionTriggerKind::Person, query, cands, &HashMap::new(), 8)
            .into_iter()
            .map(|m| m.canonical_value)
            .collect()
    }

    #[test]
    fn numeric_slot_codes_rank_exact_first_then_numerically() {
        let cands: Vec<_> = (1..=12)
            .map(|i| {
                person_with_codes(&format!("Person {i}"), &[&i.to_string()], &i.to_string(), 2, "Mission", i - 1)
            })
            .collect();
        let ones = rank_inline_mentions(InlineMentionTriggerKind::Person, "1", &cands, &HashMap::new(), 8);
        assert_eq!(
            ones.iter().map(|m| m.canonical_value.as_str()).collect::<Vec<_>>(),
            vec!["Person 1", "Person 10", "Person 11", "Person 12"]
        );
        assert!(ones[0].matched_by_code);
        assert_eq!(ones[0].slot_badge.as_deref(), Some("1"));
        assert_eq!(rank_names("12", &cands), vec!["Person 12"]);
        // A code pick is never remembered; a typed name pick is.
        assert!(!ones[0].records_memory_for_query("1"));
    }

    #[test]
    fn face_codes_lr_and_all_without_crowding_name_prefixes() {
        let people: Vec<ConfirmedMentionPerson> = ["Anders Bakke", "Kari Hansen", "Per Olsen"]
            .iter()
            .map(|n| ConfirmedMentionPerson {
                name: n.to_string(),
                located_by_number: false,
            })
            .collect();
        let nb = CaptionNameListStyle::for_language(crate::caption_names::CaptionLanguage::Bokmal);
        let mut order = 0;
        let mut cands = face_mention_candidates(&people, &nb, &mut order);
        assert_eq!(cands.len(), 4, "three faces and @lr");
        assert_eq!(cands[0].source_label, "Face · L→R");
        assert_eq!(cands[3].source_label, "3 people");
        let names: Vec<String> = people.iter().map(|p| p.name.clone()).collect();
        cands.push(
            InlineMentionCandidate::person("Anders Bakke, Kari Hansen og Per Olsen", None, 0, "3 faces", 4)
                .with_codes(&["all"], Some("All".into()))
                .as_macro(names.clone(), false),
        );

        // Empty `@` lists the faces and hides the code-only macros.
        assert_eq!(rank_names("", &cands), vec!["Anders Bakke", "Kari Hansen", "Per Olsen"]);
        assert_eq!(rank_names("f2", &cands)[0], "Kari Hansen");
        assert_eq!(rank_names("f", &cands), vec!["Anders Bakke", "Kari Hansen", "Per Olsen"]);
        // `@a` keeps the name first; exact `@all` / `@lr` jump to the top.
        assert_eq!(rank_names("a", &cands)[0], "Anders Bakke");
        let all = &rank_inline_mentions(InlineMentionTriggerKind::Person, "all", &cands, &HashMap::new(), 8)[0];
        assert_eq!(all.canonical_value, "Anders Bakke, Kari Hansen og Per Olsen");
        assert_eq!(all.metadata_person_names.as_ref(), Some(&names));
        let lr = &rank_inline_mentions(InlineMentionTriggerKind::Person, "lr", &cands, &HashMap::new(), 8)[0];
        assert_eq!(lr.canonical_value, "Fra venstre: Anders Bakke, Kari Hansen og Per Olsen");
        assert_eq!(lr.metadata_person_names.as_ref(), Some(&names));
        assert_eq!(
            lr.insertion_text(InlineMentionConfirmAction::Enter),
            "Fra venstre: Anders Bakke, Kari Hansen og Per Olsen"
        );
        assert_eq!(
            lr.insertion_text(InlineMentionConfirmAction::Tab),
            "Fra venstre: Anders Bakke, Kari Hansen og Per Olsen"
        );
        // Numbered players are labelled by their number.
        let numbered = [ConfirmedMentionPerson {
            name: "Bård Finne".into(),
            located_by_number: true,
        }];
        let rows = face_mention_candidates(&numbered, &nb, &mut 0);
        assert_eq!(rows[0].source_label, "Number · L→R");
        assert_eq!(rows[1].source_label, "1 person");
        assert_eq!(rows[1].canonical_value, "Bård Finne");
    }

    #[test]
    fn everyone_in_photo_row() {
        let nb = CaptionNameListStyle::for_language(crate::caption_names::CaptionLanguage::Bokmal);
        let row = |faces: &[&str], shown: &[&str]| everyone_in_photo_candidate(faces, shown, &nb, 50);
        assert!(row(&[], &[]).is_none());
        assert!(row(&[], &["Kari Dale"]).is_none());
        let shown = row(&[], &["Ingvild Bakkerud", "Kari Dale", "Stine Skogrand"]).unwrap();
        assert_eq!(shown.canonical_value, "Ingvild Bakkerud, Kari Dale og Stine Skogrand");
        assert_eq!(shown.source_label, "3 in photo");
        assert_eq!(
            row(&["Kari Dale", "Nora Mørk"], &["Ingvild Bakkerud", "kari dale"])
                .unwrap()
                .metadata_person_names,
            Some(vec!["Kari Dale".to_string(), "Nora Mørk".into(), "Ingvild Bakkerud".into()])
        );

        let people = |n: usize| -> Vec<InlineMentionCandidate> {
            (0..n)
                .map(|i| InlineMentionCandidate::person(format!("Person {i}"), None, 1, "In photo", i))
                .collect()
        };
        let mission = InlineMentionCandidate::person("Mission", None, 2, "Mission", 60);
        let mut listed = people(2);
        listed.extend([shown.clone(), mission]);
        assert_eq!(
            rank_names("", &listed),
            vec!["Person 0", "Person 1", shown.canonical_value.as_str(), "Mission"]
        );
        let mut crowded = people(12);
        crowded.push(shown.clone());
        let ranked = rank_names("", &crowded);
        assert_eq!(ranked.len(), 8);
        assert_eq!(ranked.last(), Some(&shown.canonical_value));
        // Typing a name finds that person, not the whole group.
        assert!(rank_names("ingvild", std::slice::from_ref(&shown)).is_empty());
        let mut two = people(2);
        two.push(shown.clone());
        assert_eq!(rank_names("all", &two)[0], shown.canonical_value);
    }

    #[test]
    fn slot_and_roster_codes_resolve_with_or_without_at() {
        let slots = [
            MentionSlot {
                roster_tag: Some("vg7".into()),
                shortcut_codes: vec!["1".into(), "vg7".into(), "h7".into()],
                ..MentionSlot::numbered(1, "Henrik Bjørdal", "Mission")
            },
            MentionSlot {
                roster_tag: Some("vg10".into()),
                shortcut_codes: vec!["2".into(), "vg10".into(), "h10".into()],
                ..MentionSlot::numbered(2, "Petter Strand", "Roster")
            },
            MentionSlot {
                roster_tag: Some("a9".into()),
                shortcut_codes: vec!["3".into(), "a9".into()],
                ..MentionSlot::numbered(3, "Bård Finne", "Roster")
            },
        ];
        assert_eq!(slots[0].slot_badge(), "1 · vg7");
        let cands = slot_mention_candidates(&slots, &mut 0);
        assert_eq!(rank_names("vg7", &cands)[0], "Henrik Bjørdal");
        assert_eq!(rank_names("h10", &cands)[0], "Petter Strand");
        assert_eq!(rank_names("3", &cands)[0], "Bård Finne");
        assert!(slots[0].matches_code_exactly("@vg7"));
        assert!(slots[1].matches_query("h1"));
        assert!(slots[2].matches_query("finne"));
        assert!(!slots[2].matches_code_exactly("a"));
        let mut staff = MentionSlot::numbered(4, "Coach", MentionSlot::STAFF_BADGE);
        staff.shortcut_codes.push("ht1".into());
        let mut all = slots.to_vec();
        all.push(staff);
        let visible = MentionSlot::visible(&all, 2);
        assert_eq!(
            visible.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["Henrik Bjørdal", "Petter Strand", "Coach"]
        );
    }

    #[test]
    fn merged_rows_keep_the_highest_priority_badge_and_union_codes() {
        let face = person_with_codes("Kari Hansen", &["f1"], "F1", 0, "Face · L→R", 0);
        let slot = person_with_codes("Kari Hansen", &["2", "VG10 "], "2 · vg10", 2, "Mission", 1);
        let ranked = rank_inline_mentions(
            InlineMentionTriggerKind::Person,
            "vg10",
            &[slot.clone(), face.clone()],
            &HashMap::new(),
            8,
        );
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].slot_badge.as_deref(), Some("F1"));
        assert_eq!(ranked[0].source_label, "Face · L→R");
        assert_eq!(ranked[0].shortcut_codes, vec!["2", "vg10", "f1"]);
        assert!(ranked[0].matched_by_code);
    }

    #[test]
    fn person_sources_follow_swift_order_and_priorities() {
        let nb = CaptionNameListStyle::for_language(crate::caption_names::CaptionLanguage::Bokmal);
        let titles = HashMap::from([(canonical_keyword_key("Kari Dale"), "ordfører".to_string())]);
        let shown = vec!["Kari Dale".to_string(), "Ola Nordmann".to_string()];
        let slots = vec![MentionSlot::numbered(1, "Petter Strand", "Mission")];
        let known = vec!["Known Person".to_string()];
        let cands = person_mention_candidates(PersonMentionSources {
            confirmed_people: &[],
            person_shown: &shown,
            folder_slots: &slots,
            person_names: vec![InlineMentionCandidate::person("Structured", None, 9, "Person Names", 0)],
            quick_list: &[],
            known_people: &known,
            folder_people: &[],
            titles: &titles,
            style: &nb,
        });
        let summary: Vec<(String, usize, String)> = cands
            .iter()
            .map(|c| (c.canonical_value.clone(), c.source_priority, c.source_label.clone()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("Kari Dale".into(), 1, "In photo".into()),
                ("Ola Nordmann".into(), 1, "In photo".into()),
                ("Kari Dale og Ola Nordmann".into(), 1, "2 in photo".into()),
                ("Petter Strand".into(), 2, "Mission".into()),
                ("Structured".into(), 3, "Person Names".into()),
                ("Known Person".into(), 5, "Known People".into()),
            ]
        );
        assert_eq!(cands[0].title.as_deref(), Some("ordfører"));
        assert_eq!(cands[3].shortcut_codes, vec!["1"]);
        assert_eq!(cands[3].slot_badge.as_deref(), Some("1"));
        // `@1` resolves the slot; the bare `@` lists the everyone row after the people.
        assert_eq!(rank_names("1", &cands)[0], "Petter Strand");
        assert_eq!(rank_names("", &cands)[2], "Kari Dale og Ola Nordmann");
    }


    #[test]
    fn memory_entries_use_swiftui_encoding() {
        // Bytes as the SwiftUI app stores them under `inlineMentionMemory`.
        let swift = br#"[{"normalizedValue":"boligbrann","kind":"keyword","count":2,"lastUsed":820068544.665894,"prefix":"b"}]"#;
        let decoded: Vec<SwiftMemoryEntry> = serde_json::from_slice(swift).unwrap();
        let entry = MemoryEntry::from(decoded[0].clone());
        assert_eq!(entry.kind, InlineMentionTriggerKind::Keyword);
        assert_eq!(entry.prefix, "b");
        assert_eq!(entry.normalized_value, "boligbrann");
        assert_eq!(entry.count, 2);
        assert_eq!(entry.last_used_unix, 820_068_544 + FOUNDATION_REFERENCE_DATE_UNIX);

        let store = InlineMentionMemoryStore { entries: vec![entry] };
        assert_eq!(
            store.scores(InlineMentionTriggerKind::Keyword, "B")["boligbrann"].count,
            2
        );
        let encoded = serde_json::to_value(SwiftMemoryEntry::from(&store.entries[0])).unwrap();
        assert_eq!(
            encoded,
            serde_json::json!({
                "kind": "keyword",
                "prefix": "b",
                "normalizedValue": "boligbrann",
                "count": 2,
                "lastUsed": 820068544.0
            })
        );
    }

}
