//! Slack-style inline `@person` and `#keyword` mention detection, candidate ranking,
//! and persisted prefix-pick memory for Description & Extended Description editing.
//!
//! Mirrors SwiftUI PRs #163, #164, and #165 (`InlineMentionService` & `InlineMentionMemoryStore`).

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
    pub fn trigger_char(self) -> char {
        match self {
            Self::Person => '@',
            Self::Keyword => '#',
        }
    }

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
            source_priority,
            source_label: source_label.into(),
            original_order,
        }
    }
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
    pub source_label: String,
    pub matched_by_title: bool,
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
                if let Some(ref title) = self.title
                    && !title.is_empty()
                {
                    format!("{title} {}", self.canonical_value)
                } else {
                    self.canonical_value.clone()
                }
            }
            (InlineMentionTriggerKind::Person, InlineMentionConfirmAction::Tab) => {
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

/// Persisted prefix-pick memory (`inline_mention_memory.json`) so frequently chosen suggestions
/// surface first the next time those first letter(s) are typed.
#[derive(Debug, Clone, Default)]
pub struct InlineMentionMemoryStore {
    entries: Vec<MemoryEntry>,
}

impl InlineMentionMemoryStore {
    const MAX_ENTRIES: usize = 250;

    pub fn load() -> Self {
        let path = app_config_dir().join("inline_mention_memory.json");
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<MemoryEntry>>(&t).ok())
            .unwrap_or_default();
        Self { entries }
    }

    pub fn save(&self) {
        let dir = app_config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("inline_mention_memory.json");
        if let Ok(json) = serde_json::to_string_pretty(&self.entries) {
            let _ = std::fs::write(&path, json);
        }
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
            Self::PersonNames => "No person names list",
            Self::Keywords => "No keyword list",
            Self::ApprovedKeywords => "Approved keywords list is empty",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::PersonNames => "Add a Person Names list in Settings to tag people with @.",
            Self::Keywords => "Add or enable a keyword list in Settings to tag keywords with #.",
            Self::ApprovedKeywords => {
                "Add entries in Settings to tag keywords with # while strict mode is on."
            }
        }
    }

    pub fn settings_link_title(self) -> &'static str {
        match self {
            Self::PersonNames => "Open Person Names Settings",
            Self::Keywords => "Open Keywords Settings",
            Self::ApprovedKeywords => "Open Approved Keywords Settings",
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

/// Deduplicates, merges across sources, filters by `query` (names/keywords always ahead of
/// person title-only matches), boosts learned prefix memory scores, and returns up to `limit` matches.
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
        let desired_key = if is_structured_kw {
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
        match_class: u8,
        match_tier: u8,
        memory_count: u32,
        memory_last_used: i64,
    }

    let mut scored: Vec<Scored<'_>> = Vec::with_capacity(keys_in_order.len());
    for dedup_key in &keys_in_order {
        let Some(item) = merged_by_key.get(dedup_key) else {
            continue;
        };
        let memory = if needle.is_empty() {
            None
        } else {
            memory_scores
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
                .copied()
        };

        if needle.is_empty() {
            scored.push(Scored {
                merged: item,
                match_class: 0,
                match_tier: 0,
                memory_count: 0,
                memory_last_used: i64::MIN,
            });
            continue;
        }

        let key = &item.search_name_key;
        let words = key.split(|c: char| c.is_whitespace() || c == '-' || c == '/');
        if key.starts_with(&needle) {
            scored.push(Scored {
                merged: item,
                match_class: 0,
                match_tier: 0,
                memory_count: memory.map(|m| m.count).unwrap_or(0),
                memory_last_used: memory.map(|m| m.last_used_unix).unwrap_or(i64::MIN),
            });
        } else if words.clone().any(|w| w.starts_with(&needle)) {
            scored.push(Scored {
                merged: item,
                match_class: 0,
                match_tier: 1,
                memory_count: memory.map(|m| m.count).unwrap_or(0),
                memory_last_used: memory.map(|m| m.last_used_unix).unwrap_or(i64::MIN),
            });
        } else if key.contains(&needle) || item.folded_synonyms.iter().any(|s| s.contains(&needle))
        {
            scored.push(Scored {
                merged: item,
                match_class: 0,
                match_tier: 2,
                memory_count: memory.map(|m| m.count).unwrap_or(0),
                memory_last_used: memory.map(|m| m.last_used_unix).unwrap_or(i64::MIN),
            });
        } else if kind == InlineMentionTriggerKind::Person
            && let Some(ref title) = item.title
        {
            let norm_title = search_fold_key(title);
            let title_words = norm_title.split(|c: char| c.is_whitespace() || c == '-' || c == '/');
            if norm_title.starts_with(&needle)
                || title_words.clone().any(|w| w.starts_with(&needle))
            {
                scored.push(Scored {
                    merged: item,
                    match_class: 1,
                    match_tier: 0,
                    memory_count: memory.map(|m| m.count).unwrap_or(0),
                    memory_last_used: memory.map(|m| m.last_used_unix).unwrap_or(i64::MIN),
                });
            } else if norm_title.contains(&needle) {
                scored.push(Scored {
                    merged: item,
                    match_class: 1,
                    match_tier: 1,
                    memory_count: memory.map(|m| m.count).unwrap_or(0),
                    memory_last_used: memory.map(|m| m.last_used_unix).unwrap_or(i64::MIN),
                });
            }
        }
    }

    scored.sort_by(|a, b| {
        a.match_class
            .cmp(&b.match_class)
            .then_with(|| b.memory_count.cmp(&a.memory_count))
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
    });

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
            source_label: s.merged.source_label.clone(),
            matched_by_title: s.match_class == 1,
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
}
